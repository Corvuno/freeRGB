//! LED layouts: named LEDs at integer grid positions inside a device rectangle.
//!
//! A layout describes *where* LEDs are, independent of how a protocol addresses
//! them. Protocols keep their own mapping from layout index to wire index.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Led {
    pub name: String,
    /// Grid position `(x, y)` with `x < width`, `y < height`.
    pub pos: (u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedLayout {
    pub width: u16,
    pub height: u16,
    pub leds: Vec<Led>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("layout has zero width or height")]
    EmptyGrid,
    #[error("LED {index} ({name}) at {pos:?} lies outside the {width}x{height} grid")]
    OutOfBounds {
        index: usize,
        name: String,
        pos: (u16, u16),
        width: u16,
        height: u16,
    },
    #[error("LED name {0:?} is used more than once")]
    DuplicateName(String),
}

impl LedLayout {
    /// Creates and validates a layout.
    pub fn new(width: u16, height: u16, leds: Vec<Led>) -> Result<Self, LayoutError> {
        let layout = Self {
            width,
            height,
            leds,
        };
        layout.validate()?;
        Ok(layout)
    }

    /// A single row of `count` LEDs, as used by strips and fans.
    pub fn strip(count: u16) -> Self {
        let leds = (0..count)
            .map(|i| Led {
                name: format!("LED {}", i + 1),
                pos: (i, 0),
            })
            .collect();
        Self {
            width: count.max(1),
            height: 1,
            leds,
        }
    }

    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.width == 0 || self.height == 0 {
            return Err(LayoutError::EmptyGrid);
        }
        let mut seen = std::collections::HashSet::new();
        for (index, led) in self.leds.iter().enumerate() {
            if led.pos.0 >= self.width || led.pos.1 >= self.height {
                return Err(LayoutError::OutOfBounds {
                    index,
                    name: led.name.clone(),
                    pos: led.pos,
                    width: self.width,
                    height: self.height,
                });
            }
            if !seen.insert(led.name.as_str()) {
                return Err(LayoutError::DuplicateName(led.name.clone()));
            }
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.leds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leds.is_empty()
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.leds.iter().position(|l| l.name == name)
    }

    /// Normalised LED centre in `0..=1` on both axes (cell centres).
    pub fn normalized_pos(&self, index: usize) -> Option<(f32, f32)> {
        let led = self.leds.get(index)?;
        Some((
            (f32::from(led.pos.0) + 0.5) / f32::from(self.width),
            (f32::from(led.pos.1) + 0.5) / f32::from(self.height),
        ))
    }
}

/// Position (`0..=1`) of a LED on the light ring of a fan: the first one is at
/// the top, the others follow clockwise.
pub fn ring_position(index: usize, count: usize) -> (f32, f32) {
    const RADIUS: f32 = 0.42;
    let angle = index as f32 / count.max(1) as f32 * std::f32::consts::TAU;
    (0.5 + RADIUS * angle.sin(), 0.5 - RADIUS * angle.cos())
}

/// Position (`0..=1`) of a LED on a strip that runs from left to right.
pub fn line_position(index: usize, count: usize) -> (f32, f32) {
    ((index as f32 + 0.5) / count.max(1) as f32, 0.5)
}

/// What a LED shows while a part is compared with its place on the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Off,
    /// Closest to the lower right corner.
    Corner,
    /// Right after the corner on the cable, which tells a mirrored ring apart.
    Next,
}

/// Marks the lower right corner of a part whose LEDs lie at `places` (`0..=1`
/// within the part, already turned and mirrored).
pub fn corner_marks(places: &[(f32, f32)], ring: bool) -> Vec<Mark> {
    let count = places.len();
    let mut marks = vec![Mark::Off; count];
    let far = |(x, y): (f32, f32)| (1.0 - x).hypot(1.0 - y);
    let mut order: Vec<f32> = places.iter().map(|p| far(*p)).collect();
    order.sort_by(f32::total_cmp);
    let Some(limit) = order.get(count.div_ceil(10).saturating_sub(1)) else {
        return marks;
    };
    // Two LEDs of a ring can be equally close.
    for (mark, place) in marks.iter_mut().zip(places) {
        if far(*place) <= limit + 1e-3 {
            *mark = Mark::Corner;
        }
    }
    let width = marks.iter().filter(|m| **m == Mark::Corner).count();
    let is_corner = |i: usize| marks[i] == Mark::Corner;
    let next: Vec<usize> = if ring {
        let last = (0..count).find(|i| is_corner(*i) && !is_corner((i + 1) % count));
        last.map_or_else(Vec::new, |last| {
            (1..=width).map(|n| (last + n) % count).collect()
        })
    } else if is_corner(0) {
        (width..2 * width).collect()
    } else {
        (1..=width)
            .filter_map(|n| (count - width).checked_sub(n))
            .collect()
    };
    for i in next {
        if let Some(mark) = marks.get_mut(i).filter(|m| **m == Mark::Off) {
            *mark = Mark::Next;
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corner_mark_follows_turns_and_tells_a_mirrored_ring_apart() {
        use crate::Orientation;
        let marks = |ring: bool, count: usize, turn: &str| {
            let turn: Orientation = serde_json::from_str(turn).unwrap();
            let places: Vec<_> = (0..count)
                .map(|i| {
                    let position = if ring { ring_position } else { line_position };
                    let (x, y) = position(i, count);
                    turn.apply(x, y)
                })
                .collect();
            let marks = corner_marks(&places, ring);
            let of = |kind| (0..count).filter(|i| marks[*i] == kind).collect::<Vec<_>>();
            (of(Mark::Corner), of(Mark::Next))
        };
        assert_eq!(marks(true, 12, "{}"), (vec![4, 5], vec![6, 7]));
        let quarter = marks(true, 12, r#"{"rotation":90}"#);
        assert_eq!(quarter, (vec![1, 2], vec![3, 4]));
        // Mirrored, the same LEDs after it lie on the other side of the corner.
        let mirrored = marks(true, 12, r#"{"flip_x":true}"#);
        assert_eq!(mirrored, (vec![7, 8], vec![9, 10]));
        assert_eq!(marks(false, 30, "{}"), (vec![27, 28, 29], vec![24, 25, 26]));
        let turned = marks(false, 30, r#"{"rotation":180}"#);
        assert_eq!(turned, (vec![0, 1, 2], vec![3, 4, 5]));
        assert_eq!(marks(false, 4, "{}"), (vec![3], vec![2]));
        assert_eq!(marks(false, 1, "{}"), (vec![0], vec![]));
        assert_eq!(marks(true, 0, "{}"), (vec![], vec![]));
    }

    fn led(name: &str, x: u16, y: u16) -> Led {
        Led {
            name: name.into(),
            pos: (x, y),
        }
    }

    #[test]
    fn strip_is_valid() {
        let s = LedLayout::strip(8);
        assert_eq!(s.len(), 8);
        s.validate().unwrap();
        assert_eq!(s.normalized_pos(0), Some((0.5 / 8.0, 0.5)));
    }

    #[test]
    fn rejects_out_of_bounds_and_duplicates() {
        assert!(matches!(
            LedLayout::new(2, 1, vec![led("a", 2, 0)]),
            Err(LayoutError::OutOfBounds { index: 0, .. })
        ));
        assert!(matches!(
            LedLayout::new(2, 1, vec![led("a", 0, 0), led("a", 1, 0)]),
            Err(LayoutError::DuplicateName(_))
        ));
        assert_eq!(LedLayout::new(0, 1, vec![]), Err(LayoutError::EmptyGrid));
    }

    #[test]
    fn serde_round_trip() {
        let l = LedLayout::new(3, 2, vec![led("x", 0, 0), led("y", 2, 1)]).unwrap();
        let json = serde_json::to_string(&l).unwrap();
        let back: LedLayout = serde_json::from_str(&json).unwrap();
        assert_eq!(l, back);
        assert_eq!(back.index_of("y"), Some(1));
    }
}
