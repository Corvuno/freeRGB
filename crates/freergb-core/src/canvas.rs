//! The effect canvas: a fixed-resolution RGB image that effects draw into and
//! devices sample from at their LED positions.

use crate::color::Rgb;
use crate::frame::Frame;
use crate::layout::LedLayout;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
    /// Pixels worth computing, sorted and unique; `None` = all of them.
    sparse: Option<Vec<usize>>,
}

impl Canvas {
    /// Creates a black canvas. Width and height are clamped to at least 1.
    pub fn new(width: usize, height: usize) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            pixels: vec![Rgb::BLACK; width * height],
            sparse: None,
        }
    }

    /// Limits [`Canvas::paint`] and [`Canvas::update`] to the pixels at these
    /// normalised positions, for a canvas that only a few LEDs look at. The
    /// other pixels keep undefined colours. `None` computes every pixel.
    pub fn set_sparse(&mut self, positions: Option<Vec<(f32, f32)>>) {
        self.sparse = positions.map(|positions| {
            let mut pixels: Vec<usize> = positions
                .into_iter()
                .map(|(x, y)| self.index_at(x, y))
                .collect();
            pixels.sort_unstable();
            pixels.dedup();
            pixels
        });
    }

    /// Computes the same pixels as `other`, which must have the same size.
    pub fn copy_sparse(&mut self, other: &Canvas) {
        self.sparse.clone_from(&other.sparse);
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn fill(&mut self, c: Rgb) {
        self.pixels.fill(c);
    }

    pub fn get(&self, x: usize, y: usize) -> Option<Rgb> {
        (x < self.width && y < self.height).then(|| self.pixels[y * self.width + x])
    }

    pub fn set(&mut self, x: usize, y: usize, c: Rgb) {
        if x < self.width && y < self.height {
            self.pixels[y * self.width + x] = c;
        }
    }

    /// Calls `f(x_norm, y_norm)` for every pixel centre and stores the result.
    pub fn paint(&mut self, mut f: impl FnMut(f32, f32) -> Rgb) {
        let (w, h) = (self.width as f32, self.height as f32);
        self.update(|x, y, pixel| *pixel = f((x as f32 + 0.5) / w, (y as f32 + 0.5) / h));
    }

    /// Calls `f(x, y, pixel)` for every pixel, or only for the sparse ones.
    pub fn update(&mut self, mut f: impl FnMut(usize, usize, &mut Rgb)) {
        let width = self.width;
        if let Some(sparse) = &self.sparse {
            for &i in sparse {
                f(i % width, i / width, &mut self.pixels[i]);
            }
            return;
        }
        for (y, row) in self.pixels.chunks_exact_mut(width).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                f(x, y, pixel);
            }
        }
    }

    /// Nearest-pixel sample at normalised coordinates `0..=1`.
    pub fn sample(&self, xn: f32, yn: f32) -> Rgb {
        self.pixels[self.index_at(xn, yn)]
    }

    fn index_at(&self, xn: f32, yn: f32) -> usize {
        let x = ((xn.clamp(0.0, 1.0) * self.width as f32) as usize).min(self.width - 1);
        let y = ((yn.clamp(0.0, 1.0) * self.height as f32) as usize).min(self.height - 1);
        y * self.width + x
    }

    /// Like [`Canvas::sample_layout`], with the device turned or mirrored
    /// inside its region.
    pub fn sample_layout_oriented(
        &self,
        layout: &LedLayout,
        region: Region,
        orientation: Orientation,
    ) -> Frame {
        let colors = (0..layout.len())
            .map(|i| {
                let (lx, ly) = layout.normalized_pos(i).unwrap_or((0.0, 0.0));
                let (lx, ly) = orientation.apply(lx, ly);
                self.sample(region.x + lx * region.w, region.y + ly * region.h)
            })
            .collect();
        Frame::from_colors(colors)
    }

    /// Samples one colour per LED of `layout`, assuming the device spans the
    /// whole canvas. Placement of devices on a shared canvas is handled by the
    /// caller via `region`.
    pub fn sample_layout(&self, layout: &LedLayout, region: Region) -> Frame {
        let colors = (0..layout.len())
            .map(|i| {
                let (lx, ly) = layout.normalized_pos(i).unwrap_or((0.0, 0.0));
                self.sample(region.x + lx * region.w, region.y + ly * region.h)
            })
            .collect();
        Frame::from_colors(colors)
    }
}

/// Normalised rectangle on the canvas that a device occupies.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Region {
    /// Checks that the rectangle is finite, starts inside the canvas and has a
    /// usable size. Parts reaching past the canvas edge sample the border.
    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
            && (0.0..=1.0).contains(&self.x)
            && (0.0..=1.0).contains(&self.y)
            && (0.01..=1.0).contains(&self.w)
            && (0.01..=1.0).contains(&self.h)
    }

    pub const FULL: Region = Region {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };
}

impl Default for Region {
    fn default() -> Self {
        Self::FULL
    }
}

/// Clockwise quarter turns, serialised as degrees (`0`, `90`, `180`, `270`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl TryFrom<u16> for Rotation {
    type Error = String;

    fn try_from(degrees: u16) -> Result<Self, Self::Error> {
        match degrees {
            0 => Ok(Self::Deg0),
            90 => Ok(Self::Deg90),
            180 => Ok(Self::Deg180),
            270 => Ok(Self::Deg270),
            other => Err(format!("rotation must be 0, 90, 180 or 270, not {other}")),
        }
    }
}

impl From<Rotation> for u16 {
    fn from(r: Rotation) -> u16 {
        match r {
            Rotation::Deg0 => 0,
            Rotation::Deg90 => 90,
            Rotation::Deg180 => 180,
            Rotation::Deg270 => 270,
        }
    }
}

/// How a device is turned inside its canvas region. Mirroring happens first,
/// in the device's own coordinates, then the clockwise rotation. The region
/// itself keeps its size; only the LED positions inside it move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Orientation {
    #[serde(default)]
    pub rotation: Rotation,
    /// Mirror left to right.
    #[serde(default)]
    pub flip_x: bool,
    /// Mirror top to bottom.
    #[serde(default)]
    pub flip_y: bool,
}

impl Orientation {
    /// Maps a normalised LED position (`0..=1`, y pointing down) to its
    /// position inside the region.
    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let x = if self.flip_x { 1.0 - x } else { x };
        let y = if self.flip_y { 1.0 - y } else { y };
        match self.rotation {
            Rotation::Deg0 => (x, y),
            Rotation::Deg90 => (1.0 - y, x),
            Rotation::Deg180 => (1.0 - x, 1.0 - y),
            Rotation::Deg270 => (y, 1.0 - x),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_corners() {
        let mut c = Canvas::new(4, 2);
        c.set(0, 0, Rgb::RED);
        c.set(3, 1, Rgb::BLUE);
        assert_eq!(c.sample(0.0, 0.0), Rgb::RED);
        assert_eq!(c.sample(1.0, 1.0), Rgb::BLUE);
        assert_eq!(c.get(4, 0), None);
    }

    #[test]
    fn sparse_canvas_computes_each_requested_pixel_once() {
        let mut c = Canvas::new(8, 4);
        c.set_sparse(Some(vec![(0.0, 0.0), (1.0, 1.0), (0.01, 0.01)]));
        let mut calls = 0;
        c.paint(|_, _| {
            calls += 1;
            Rgb::RED
        });
        assert_eq!(calls, 2);
        assert_eq!(c.get(7, 3), Some(Rgb::RED));
        assert_eq!(c.get(3, 2), Some(Rgb::BLACK));
        c.set_sparse(None);
        c.paint(|_, _| Rgb::GREEN);
        assert_eq!(c.get(3, 2), Some(Rgb::GREEN));
    }

    #[test]
    fn layout_sampling_is_deterministic() {
        let mut c = Canvas::new(8, 1);
        c.paint(|x, _| if x < 0.5 { Rgb::RED } else { Rgb::GREEN });
        let layout = LedLayout::strip(4);
        let f = c.sample_layout(&layout, Region::FULL);
        assert_eq!(f.colors(), &[Rgb::RED, Rgb::RED, Rgb::GREEN, Rgb::GREEN]);

        let left_half = Region {
            w: 0.5,
            ..Region::FULL
        };
        let f = c.sample_layout(&layout, left_half);
        assert!(f.colors().iter().all(|&c| c == Rgb::RED));
    }

    #[test]
    fn every_orientation_moves_the_corners() {
        use Rotation::*;
        // Where the device's top-left and top-right corners end up.
        let cases = [
            (Deg0, false, false, (0.0, 0.0), (1.0, 0.0)),
            (Deg90, false, false, (1.0, 0.0), (1.0, 1.0)),
            (Deg180, false, false, (1.0, 1.0), (0.0, 1.0)),
            (Deg270, false, false, (0.0, 1.0), (0.0, 0.0)),
            (Deg0, true, false, (1.0, 0.0), (0.0, 0.0)),
            (Deg90, true, false, (1.0, 1.0), (1.0, 0.0)),
            (Deg180, true, false, (0.0, 1.0), (1.0, 1.0)),
            (Deg270, true, false, (0.0, 0.0), (0.0, 1.0)),
            (Deg0, false, true, (0.0, 1.0), (1.0, 1.0)),
            (Deg90, false, true, (0.0, 0.0), (0.0, 1.0)),
            (Deg180, false, true, (1.0, 0.0), (0.0, 0.0)),
            (Deg270, false, true, (1.0, 1.0), (1.0, 0.0)),
            (Deg0, true, true, (1.0, 1.0), (0.0, 1.0)),
            (Deg90, true, true, (0.0, 1.0), (0.0, 0.0)),
            (Deg180, true, true, (0.0, 0.0), (1.0, 0.0)),
            (Deg270, true, true, (1.0, 0.0), (1.0, 1.0)),
        ];
        for (rotation, flip_x, flip_y, left, right) in cases {
            let o = Orientation {
                rotation,
                flip_x,
                flip_y,
            };
            assert_eq!(o.apply(0.0, 0.0), left, "{o:?}");
            assert_eq!(o.apply(1.0, 0.0), right, "{o:?}");
        }
    }

    #[test]
    fn oriented_strip_runs_along_the_canvas() {
        let mut c = Canvas::new(4, 4);
        c.paint(|_, y| if y < 0.5 { Rgb::RED } else { Rgb::GREEN });
        let strip = LedLayout::strip(4);
        let sample = |rotation| {
            let o = Orientation {
                rotation,
                ..Default::default()
            };
            c.sample_layout_oriented(&strip, Region::FULL, o)
                .colors()
                .to_vec()
        };
        let (r, g) = (Rgb::RED, Rgb::GREEN);
        assert_eq!(sample(Rotation::Deg90), [r, r, g, g]);
        assert_eq!(sample(Rotation::Deg270), [g, g, r, r]);
        assert_eq!(
            c.sample_layout_oriented(&strip, Region::FULL, Orientation::default()),
            c.sample_layout(&strip, Region::FULL)
        );
    }

    #[test]
    fn rotation_is_serialised_as_degrees() {
        let o: Orientation = serde_json::from_str(r#"{"rotation":270}"#).unwrap();
        assert_eq!(o.rotation, Rotation::Deg270);
        assert_eq!(
            serde_json::to_string(&o).unwrap(),
            r#"{"rotation":270,"flip_x":false,"flip_y":false}"#
        );
        assert!(serde_json::from_str::<Orientation>(r#"{"rotation":45}"#).is_err());
    }
}
