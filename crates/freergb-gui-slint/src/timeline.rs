//! The drawing board for effects on a timeline: painting, moving and removing
//! colours in rows. Pure logic; `lighting.rs` connects it to the page.

use freergb_core::Rgb;
use freergb_effects::timeline::{color_at, Point, MAX_POINTS, MAX_ROWS};
use std::time::{Duration, Instant};

pub type Rows = Vec<Vec<Point>>;

/// Movements shorter than this are a click.
const CLICK: f32 = 0.008;
/// How quickly a soft stroke turns into the colour next to it.
const SOFT_EDGE: f32 = 0.03;
/// Edits that follow each other faster than this are undone together.
const TOGETHER: Duration = Duration::from_millis(700);
const UNDO_STEPS: usize = 50;

enum Gesture {
    Move {
        row: usize,
        index: usize,
        before: Vec<Point>,
        at: f32,
    },
    Paint {
        row: usize,
        from: f32,
        before: Vec<Point>,
        painted: bool,
        /// The only point of the row, if the stroke began on it. Moving it
        /// would change nothing, so a drag paints and a click selects it.
        on: Option<usize>,
    },
}

pub struct Board {
    pub brush: Rgb,
    /// Row and index of the point that the colour and the keys change.
    pub selected: Option<(usize, usize)>,
    gesture: Option<Gesture>,
    undo: Vec<Rows>,
    remembered: Option<Instant>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            brush: Rgb::new(0, 155, 222),
            selected: None,
            gesture: None,
            undo: Vec::new(),
            remembered: None,
        }
    }
}

fn insert(row: &mut Vec<Point>, at: f32, color: Rgb) -> usize {
    let index = row.partition_point(|p| p.at <= at);
    row.insert(index, Point { at, color });
    index
}

/// The point next to `at`, no further away than `reach`.
pub fn hit(row: &[Point], at: f32, reach: f32) -> Option<usize> {
    let distance = |i: &usize| (row[*i].at - at).abs();
    (0..row.len())
        .filter(|i| distance(i) <= reach)
        // Of two at the same place the later one, which lies on top.
        .min_by(|a, b| distance(a).total_cmp(&distance(b)).then(b.cmp(a)))
}

/// Paints `from..to` and leaves the rest of the row as it was.
fn paint(before: &[Point], from: f32, to: f32, color: Rgb, smooth: bool) -> Option<Vec<Point>> {
    let (from, to) = (from.min(to), from.max(to));
    let old = |at: f32| Point {
        at,
        color: color_at(before, at.min(0.9999), smooth),
    };
    let edge = if smooth { SOFT_EDGE } else { 0.0 };
    let (left, right) = (from - edge, to + edge);
    // A soft edge beyond the end or the start goes on at the other side.
    let (first, last) = (right - 1.0, 1.0 + left);
    let mut row = Vec::new();
    if smooth && first >= 0.0 && first < left {
        row.push(old(first));
    }
    let kept = |p: &&Point| p.at < left && (!smooth || p.at > first);
    row.extend(before.iter().filter(kept));
    if smooth && left > 0.0 {
        row.push(old(left));
    } else if !smooth && from > 0.0 && row.is_empty() {
        // Colours hold over the end, so the start needs its own point.
        row.push(old(0.0));
    }
    row.push(Point { at: from, color });
    if smooth {
        row.push(Point { at: to, color });
    }
    if right < 1.0 {
        row.push(old(right));
    }
    let kept = |p: &&Point| p.at > right && (!smooth || p.at < last);
    row.extend(before.iter().filter(kept));
    if smooth && last <= 1.0 && last > right {
        row.push(old(last));
    }
    (row.len() <= MAX_POINTS).then_some(row)
}

impl Board {
    /// Another drawing is on the board.
    pub fn reset(&mut self) {
        self.selected = None;
        self.gesture = None;
        self.undo.clear();
        self.remembered = None;
    }

    fn remember(&mut self, rows: &Rows) {
        let now = Instant::now();
        let together = self
            .remembered
            .is_some_and(|at| now.duration_since(at) < TOGETHER);
        self.remembered = Some(now);
        if !together {
            self.push_undo(rows.clone());
        }
    }

    fn push_undo(&mut self, rows: Rows) {
        if self.undo.last() != Some(&rows) {
            self.undo.push(rows);
        }
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
    }

    /// Makes the next change a step of its own.
    fn new_step(&mut self, rows: &Rows) {
        self.push_undo(rows.clone());
        self.remembered = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn undo(&mut self, rows: &mut Rows) {
        self.remembered = None;
        self.gesture = None;
        self.selected = None;
        while let Some(old) = self.undo.pop() {
            if old != *rows {
                *rows = old;
                break;
            }
        }
    }

    /// Forgets a selection that no longer exists.
    pub fn check(&mut self, rows: &Rows) {
        let exists = |(row, index): (usize, usize)| rows.get(row).is_some_and(|r| index < r.len());
        self.selected = self.selected.filter(|s| exists(*s));
    }

    pub fn press(&mut self, rows: &Rows, row: usize, at: f32, reach: f32) {
        let Some(points) = rows.get(row) else { return };
        let before = points.clone();
        self.gesture = Some(match hit(points, at, reach) {
            Some(index) if points.len() > 1 => {
                self.selected = Some((row, index));
                self.brush = points[index].color;
                Gesture::Move {
                    row,
                    index,
                    before,
                    at,
                }
            }
            on => {
                self.selected = None;
                Gesture::Paint {
                    row,
                    from: at.clamp(0.0, 1.0),
                    before,
                    painted: false,
                    on,
                }
            }
        });
    }

    /// The pointer moved with the button down; `away` = well off the row.
    pub fn drag(&mut self, rows: &mut Rows, at: f32, away: bool, smooth: bool) {
        match &mut self.gesture {
            Some(Gesture::Move {
                row,
                index,
                before,
                at: grabbed,
            }) => {
                let Some(points) = rows.get_mut(*row) else {
                    return;
                };
                let mut next = before.clone();
                if away && next.len() > 1 {
                    next.remove(*index);
                    self.selected = None;
                } else {
                    let low = index.checked_sub(1).map_or(0.0, |i| before[i].at);
                    let high = before.get(*index + 1).map_or(1.0, |p| p.at);
                    next[*index].at = (before[*index].at + at - *grabbed).clamp(low, high);
                    self.selected = Some((*row, *index));
                }
                *points = next;
            }
            Some(Gesture::Paint {
                row,
                from,
                before,
                painted,
                ..
            }) => {
                let at = at.clamp(0.0, 1.0);
                if !*painted && (at - *from).abs() < CLICK {
                    return;
                }
                *painted = true;
                let next = paint(before, *from, at, self.brush, smooth);
                if let (Some(points), Some(next)) = (rows.get_mut(*row), next) {
                    *points = next;
                }
            }
            None => {}
        }
    }

    pub fn release(&mut self, rows: &mut Rows) {
        let (row, before) = match self.gesture.take() {
            Some(Gesture::Move { row, before, .. }) => (row, before),
            Some(Gesture::Paint {
                row,
                from,
                before,
                painted,
                on,
            }) => {
                if let (false, Some(points)) = (painted, rows.get_mut(row)) {
                    if let Some(index) = on {
                        self.selected = Some((row, index));
                        self.brush = points[index].color;
                    } else if points.len() < MAX_POINTS {
                        insert(points, from, self.brush);
                    }
                }
                (row, before)
            }
            None => return,
        };
        if rows.get(row).is_some_and(|now| *now != before) {
            let mut old = rows.clone();
            old[row] = before;
            self.new_step(&old);
        }
    }

    /// Picks a colour to paint with; a selected point takes it on.
    pub fn set_brush(&mut self, rows: &mut Rows, color: Rgb) {
        self.brush = color;
        if let Some((row, index)) = self.selected {
            self.remember(rows);
            rows[row][index].color = color;
        }
    }

    /// Selects the next (`1`) or previous (`-1`) point of a row.
    pub fn step(&mut self, rows: &Rows, row: usize, by: i32) {
        let Some(points) = rows.get(row) else { return };
        let count = points.len() as i32;
        let index = match self.selected {
            Some((selected, index)) if selected == row => (index as i32 + by).rem_euclid(count),
            _ if by > 0 => 0,
            _ => count - 1,
        } as usize;
        self.selected = Some((row, index));
        self.brush = points[index].color;
    }

    /// Moves the selected point by a fraction of the duration.
    pub fn nudge(&mut self, rows: &mut Rows, by: f32) {
        let Some((row, index)) = self.selected else {
            return;
        };
        self.remember(rows);
        let points = &mut rows[row];
        let low = index.checked_sub(1).map_or(0.0, |i| points[i].at);
        let high = points.get(index + 1).map_or(1.0, |p| p.at);
        points[index].at = (points[index].at + by).clamp(low, high);
    }

    /// Adds a point with the current colour and selects it.
    pub fn add(&mut self, rows: &mut Rows, row: usize, at: f32) {
        if rows.get(row).is_some_and(|r| r.len() < MAX_POINTS) {
            self.new_step(rows);
            self.selected = Some((row, insert(&mut rows[row], at, self.brush)));
        }
    }

    pub fn remove(&mut self, rows: &mut Rows) {
        if let Some((row, index)) = self.selected.filter(|(row, _)| rows[*row].len() > 1) {
            self.new_step(rows);
            rows[row].remove(index);
            self.selected = None;
        }
    }

    pub fn clear(&mut self, rows: &mut Rows) {
        self.new_step(rows);
        self.selected = None;
        for row in rows {
            *row = vec![Point {
                at: 0.0,
                color: Rgb::BLACK,
            }];
        }
    }

    /// A new row starts as a copy of the last one.
    pub fn add_row(&mut self, rows: &mut Rows) {
        if rows.len() < MAX_ROWS {
            self.new_step(rows);
            rows.extend(rows.last().cloned());
        }
    }

    pub fn remove_row(&mut self, rows: &mut Rows, row: usize) {
        if rows.len() > 1 && row < rows.len() {
            self.new_step(rows);
            self.selected = None;
            rows.remove(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freergb_effects::timeline::validate;

    fn black() -> Rows {
        vec![vec![Point {
            at: 0.0,
            color: Rgb::BLACK,
        }]]
    }

    fn stroke(board: &mut Board, rows: &mut Rows, from: f32, to: f32, smooth: bool) {
        board.press(rows, 0, from, 0.01);
        for i in 1..=10 {
            let at = from + (to - from) * i as f32 / 10.0;
            board.drag(rows, at, false, smooth);
        }
        board.release(rows);
        validate(rows).unwrap();
    }

    #[test]
    fn a_stroke_only_changes_what_it_covers() {
        for smooth in [true, false] {
            for (from, to) in [(0.3, 0.5), (0.5, 0.3), (0.0, 0.2), (0.8, 1.0), (0.0, 1.0)] {
                let (mut board, mut rows) = (Board::default(), black());
                board.brush = Rgb::RED;
                stroke(&mut board, &mut rows, from, to, smooth);
                let (low, high) = (from.min(to), from.max(to));
                for i in 0..100 {
                    let at = i as f32 / 100.0;
                    let color = color_at(&rows[0], at, smooth);
                    let far = |edge: f32| {
                        let d = (at - edge).abs();
                        d.min(1.0 - d) > 0.05
                    };
                    if at > low + 0.005 && at < high - 0.005 {
                        assert_eq!(color, Rgb::RED, "{from}..{to} at {at}, {smooth}");
                    } else if (at < low || at > high) && far(low) && far(high) {
                        assert_eq!(color, Rgb::BLACK, "{from}..{to} at {at}, {smooth}");
                    }
                }
            }
        }
    }

    #[test]
    fn painting_over_keeps_the_rest_and_undo_takes_back_one_stroke() {
        let (mut board, mut rows) = (Board::default(), black());
        board.brush = Rgb::RED;
        stroke(&mut board, &mut rows, 0.2, 0.6, false);
        let red = rows.clone();
        board.set_brush(&mut rows, Rgb::BLUE);
        assert_eq!(rows, red, "choosing a colour does not repaint the stroke");
        stroke(&mut board, &mut rows, 0.4, 0.8, false);
        let at = |at| color_at(&rows[0], at, false);
        assert_eq!(
            [at(0.1), at(0.3), at(0.5), at(0.7), at(0.9)],
            [Rgb::BLACK, Rgb::RED, Rgb::BLUE, Rgb::BLUE, Rgb::BLACK]
        );
        board.undo(&mut rows);
        assert_eq!(rows, red);
        board.undo(&mut rows);
        assert_eq!(rows, black());
        assert!(!board.can_undo());
    }

    #[test]
    fn a_click_adds_a_point_and_a_drag_moves_or_removes_it() {
        let (mut board, mut rows) = (Board::default(), black());
        board.brush = Rgb::RED;
        board.press(&rows, 0, 0.5, 0.01);
        board.release(&mut rows);
        assert_eq!(rows[0].len(), 2);
        assert_eq!(board.selected, None);

        // Grabbed a little beside its middle, it does not jump.
        board.press(&rows, 0, 0.505, 0.01);
        assert_eq!(board.selected, Some((0, 1)));
        board.release(&mut rows);
        assert_eq!(rows[0][1].at, 0.5);
        board.set_brush(&mut rows, Rgb::GREEN);
        assert_eq!(rows[0][1].color, Rgb::GREEN);

        board.press(&rows, 0, 0.5, 0.01);
        board.drag(&mut rows, 5.0, false, true);
        assert_eq!(rows[0][1].at, 1.0);
        board.drag(&mut rows, 0.7, true, true);
        assert_eq!(rows[0].len(), 1);
        board.drag(&mut rows, 0.7, false, true);
        assert!((rows[0][1].at - 0.7).abs() < 1e-6, "back on the row");
        board.drag(&mut rows, 0.7, true, true);
        board.release(&mut rows);
        assert_eq!(rows, black());

        // The last point of a row stays.
        board.press(&rows, 0, 0.0, 0.01);
        board.drag(&mut rows, 0.0, true, true);
        board.release(&mut rows);
        assert_eq!(rows[0].len(), 1);
        board.undo(&mut rows);
        assert_eq!(rows[0][1].color, Rgb::GREEN);
    }

    #[test]
    fn keys_and_rows() {
        let (mut board, mut rows) = (Board::default(), black());
        board.add(&mut rows, 0, 0.5);
        assert_eq!(board.selected, Some((0, 1)));
        board.nudge(&mut rows, 0.01);
        assert!((rows[0][1].at - 0.51).abs() < 1e-6);
        board.step(&rows, 0, 1);
        assert_eq!(board.selected, Some((0, 0)));
        board.nudge(&mut rows, -1.0);
        assert_eq!(rows[0][0].at, 0.0);
        board.step(&rows, 0, -1);
        board.remove(&mut rows);
        board.step(&rows, 0, 1);
        board.remove(&mut rows);
        assert_eq!(rows[0].len(), 1);

        for _ in 0..10 {
            board.add_row(&mut rows);
        }
        validate(&rows).unwrap();
        assert_eq!(rows.len(), MAX_ROWS);
        for _ in 0..10 {
            board.remove_row(&mut rows, 0);
        }
        assert_eq!(rows.len(), 1);

        // However much is drawn, the service accepts it.
        for i in 0..200 {
            let from = (i * 37 % 100) as f32 / 100.0;
            stroke(&mut board, &mut rows, from, (from + 0.02).min(1.0), true);
            board.add(&mut rows, 0, from);
        }
        validate(&rows).unwrap();
        board.clear(&mut rows);
        assert_eq!(rows, black());
    }

    #[test]
    fn the_selection_never_points_nowhere() {
        let (mut board, mut rows) = (Board::default(), black());
        board.add(&mut rows, 0, 0.5);
        board.check(&black());
        assert_eq!(board.selected, None);
        assert_eq!(hit(&rows[0], 0.3, 0.1), None);
        assert_eq!(hit(&rows[0], 0.45, 0.1), Some(1));
    }
}
