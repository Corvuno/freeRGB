//! Effects drawn by the user: colours painted along a time axis, in one or
//! more rows that share the canvas. The drawing repeats without a seam.

use crate::Effect;
use freergb_core::{Canvas, Rgb};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const MAX_ROWS: usize = 6;
pub const MAX_POINTS: usize = 64;

/// A colour at a moment, given as a fraction (0..=1) of the duration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at: f32,
    pub color: Rgb,
}

/// How the rows lie on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// First row on the left, last row on the right.
    #[default]
    Across,
    /// First row at the top, last row at the bottom.
    Down,
}

/// Checks 1..=MAX_ROWS rows of 1..=MAX_POINTS points in ascending order.
pub fn validate(rows: &[Vec<Point>]) -> Result<(), String> {
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return Err(format!(
            "a drawn effect needs 1..={MAX_ROWS} rows, got {}",
            rows.len()
        ));
    }
    for (i, row) in rows.iter().enumerate() {
        if row.is_empty() || row.len() > MAX_POINTS {
            return Err(format!(
                "row {i}: needs 1..={MAX_POINTS} points, got {}",
                row.len()
            ));
        }
        if row.iter().any(|p| !(0.0..=1.0).contains(&p.at)) {
            return Err(format!("row {i}: points must lie in 0..=1"));
        }
        if row.windows(2).any(|w| w[0].at > w[1].at) {
            return Err(format!("row {i}: points must be in ascending order"));
        }
    }
    Ok(())
}

/// Colour of a row at `phase` (0..1). Between two points the colour fades, or
/// with `smooth` off the earlier one stays. The end continues at the start.
pub fn color_at(row: &[Point], phase: f32, smooth: bool) -> Rgb {
    let next = row.partition_point(|p| p.at <= phase);
    let Some(before) = next
        .checked_sub(1)
        .map_or(row.last(), |previous| row.get(previous))
    else {
        return Rgb::BLACK;
    };
    if !smooth {
        return before.color;
    }
    let after = row.get(next).unwrap_or(&row[0]);
    let span = (after.at - before.at).rem_euclid(1.0);
    if span <= f32::EPSILON {
        return before.color;
    }
    let passed = (phase - before.at).rem_euclid(1.0);
    before.color.lerp(after.color, passed / span)
}

pub struct Timeline {
    pub rows: Vec<Vec<Point>>,
    pub duration: Duration,
    pub smooth: bool,
    pub direction: Direction,
}

impl Effect for Timeline {
    fn name(&self) -> &str {
        "Timeline"
    }

    fn render(&mut self, t: Duration, canvas: &mut Canvas) {
        let phase = (t.as_secs_f64() / self.duration.as_secs_f64()).fract() as f32;
        let colors: Vec<Rgb> = self
            .rows
            .iter()
            .map(|row| color_at(row, phase, self.smooth))
            .collect();
        let Some(last) = colors.len().checked_sub(1) else {
            canvas.fill(Rgb::BLACK);
            return;
        };
        let (smooth, direction) = (self.smooth, self.direction);
        canvas.paint(|x, y| {
            let place = match direction {
                Direction::Across => x,
                Direction::Down => y,
            } * colors.len() as f32;
            if !smooth {
                return colors[(place as usize).min(last)];
            }
            // Pure colour in the middle of a row, blended towards its neighbours.
            let place = (place - 0.5).clamp(0.0, last as f32);
            let row = place as usize;
            colors[row].lerp(colors[(row + 1).min(last)], place.fract())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EffectSpec;

    fn point(at: f32, color: Rgb) -> Point {
        Point { at, color }
    }

    #[test]
    fn colours_fade_or_hold_and_wrap_around() {
        let row = [point(0.25, Rgb::RED), point(0.75, Rgb::BLUE)];
        assert_eq!(color_at(&row, 0.25, true), Rgb::RED);
        assert_eq!(color_at(&row, 0.5, true), Rgb::new(128, 0, 128));
        assert_eq!(color_at(&row, 0.0, true), Rgb::new(128, 0, 128), "seamless");
        assert_eq!(color_at(&row, 0.7, false), Rgb::RED);
        assert_eq!(color_at(&row, 0.1, false), Rgb::BLUE, "holds over the end");
        assert_eq!(color_at(&row[..1], 0.9, true), Rgb::RED);
        assert_eq!(color_at(&[], 0.5, true), Rgb::BLACK);
        // Two points at the same moment are a hard edge.
        let edge = [
            point(0.0, Rgb::RED),
            point(0.5, Rgb::RED),
            point(0.5, Rgb::BLUE),
            point(1.0, Rgb::BLUE),
        ];
        assert_eq!(color_at(&edge, 0.499, true), Rgb::RED);
        assert_eq!(color_at(&edge, 0.5, true), Rgb::BLUE);
        assert_eq!(color_at(&edge, 0.999, true), Rgb::BLUE);
    }

    #[test]
    fn rows_share_the_canvas() {
        let rows = vec![vec![point(0.0, Rgb::RED)], vec![point(0.0, Rgb::BLUE)]];
        let render = |smooth, direction| {
            let mut canvas = Canvas::new(40, 40);
            Timeline {
                rows: rows.clone(),
                duration: Duration::from_secs(1),
                smooth,
                direction,
            }
            .render(Duration::from_millis(1700), &mut canvas);
            canvas
        };
        let hard = render(false, Direction::Across);
        assert_eq!(hard.sample(0.49, 0.9), Rgb::RED);
        assert_eq!(hard.sample(0.51, 0.1), Rgb::BLUE);
        let down = render(false, Direction::Down);
        assert_eq!(down.sample(0.9, 0.1), Rgb::RED);
        assert_eq!(down.sample(0.1, 0.9), Rgb::BLUE);
        let soft = render(true, Direction::Across);
        assert_eq!(soft.sample(0.0, 0.5), Rgb::RED);
        assert_eq!(soft.sample(1.0, 0.5), Rgb::BLUE);
        let middle = soft.sample(0.5, 0.5);
        assert!(middle.r > 100 && middle.b > 100, "{middle:?}");
    }

    #[test]
    fn validation_and_short_json() {
        let red = |at| point(at, Rgb::RED);
        assert!(validate(&[vec![red(0.0), red(0.5), red(0.5)]]).is_ok());
        assert!(validate(&[]).is_err());
        assert!(validate(&[vec![]]).is_err());
        assert!(validate(&vec![vec![red(0.0)]; MAX_ROWS + 1]).is_err());
        assert!(validate(&[vec![red(0.0); MAX_POINTS + 1]]).is_err());
        assert!(validate(&[vec![red(0.6), red(0.5)]]).is_err());
        assert!(validate(&[vec![red(f32::NAN)]]).is_err());
        assert!(validate(&[vec![red(1.1)]]).is_err());

        let json = r#"{"type":"timeline","duration_ms":2000,
            "rows":[[{"at":0.0,"color":{"r":1,"g":2,"b":3}}]]}"#;
        let spec: EffectSpec = serde_json::from_str(json).unwrap();
        spec.validate().unwrap();
        assert!(matches!(
            spec,
            EffectSpec::Timeline {
                smooth: true,
                direction: Direction::Across,
                ..
            }
        ));
    }
}
