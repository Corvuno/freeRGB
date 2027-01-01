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

    /// The colours at the places of the LEDs, see [`led_places`].
    pub fn sample_places(&self, places: &[(f32, f32)]) -> Frame {
        Frame::from_colors(places.iter().map(|(x, y)| self.sample(*x, *y)).collect())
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

/// Width of the canvas divided by its height, as the layout draws it. Turning
/// by anything but a quarter needs it to keep the shape of a device.
pub const CANVAS_ASPECT: f32 = 1.65;

/// A clockwise turn in whole degrees (`0..360`), serialised as that number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct Rotation(u16);

impl Rotation {
    /// The nearest number of quarter turns (`0..4`).
    fn quarters(self) -> u16 {
        (self.0 + 45) / 90 % 4
    }

    /// What is left after the quarter turns, in degrees (`-45..45`).
    fn rest(self) -> f32 {
        f32::from((self.0 + 45) % 90) - 45.0
    }
}

impl TryFrom<u16> for Rotation {
    type Error = String;

    fn try_from(degrees: u16) -> Result<Self, Self::Error> {
        if degrees < 360 {
            Ok(Self(degrees))
        } else {
            Err(format!("rotation must be below 360, not {degrees}"))
        }
    }
}

impl From<Rotation> for u16 {
    fn from(r: Rotation) -> u16 {
        r.0
    }
}

/// How a device is turned inside its canvas region. Mirroring happens first,
/// in the device's own coordinates, then the clockwise rotation. A quarter turn
/// keeps the region and only moves the LEDs inside it.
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
    /// position in a square that turns around its centre. The corners can leave
    /// `0..=1` unless the turn is a multiple of 90 degrees.
    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = self.quarter(x, y);
        let (dx, dy) = self.tilt(x - 0.5, y - 0.5);
        (0.5 + dx, 0.5 + dy)
    }

    /// Like [`Orientation::apply`], but only to the nearest quarter turn: the
    /// position along the sides of the region, before those are tilted.
    pub fn quarter(self, x: f32, y: f32) -> (f32, f32) {
        let x = if self.flip_x { 1.0 - x } else { x };
        let y = if self.flip_y { 1.0 - y } else { y };
        match self.rotation.quarters() {
            0 => (x, y),
            1 => (1.0 - y, x),
            2 => (1.0 - x, 1.0 - y),
            _ => (y, 1.0 - x),
        }
    }

    /// Where on the canvas a normalised LED position lies for a device in
    /// `region`. The quarter turns stay inside the region, the rest turns the
    /// region itself around its centre.
    pub fn place(self, x: f32, y: f32, region: Region) -> (f32, f32) {
        let (x, y) = self.quarter(x, y);
        if self.rotation.rest() == 0.0 {
            return (region.x + x * region.w, region.y + y * region.h);
        }
        let (dx, dy) = self.tilt((x - 0.5) * region.w * CANVAS_ASPECT, (y - 0.5) * region.h);
        (
            region.x + region.w / 2.0 + dx / CANVAS_ASPECT,
            region.y + region.h / 2.0 + dy,
        )
    }

    /// The part of the turn that is left after the quarter turns.
    pub fn without_quarters(self) -> Self {
        Self {
            rotation: Rotation((self.rotation.0 + 360 - 90 * self.rotation.quarters()) % 360),
            ..Self::default()
        }
    }

    fn tilt(self, x: f32, y: f32) -> (f32, f32) {
        if self.rotation.rest() == 0.0 {
            return (x, y);
        }
        let (sin, cos) = self.rotation.rest().to_radians().sin_cos();
        (x * cos - y * sin, x * sin + y * cos)
    }
}

/// LEDs that have a place of their own, apart from the rest of their device,
/// such as a number pad that can be taken off the keyboard.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub leds: Vec<u16>,
    pub region: Region,
    #[serde(default)]
    pub orientation: Orientation,
}

impl Block {
    /// The LEDs of the device in the block, and the rest.
    pub fn divide(&self, leds: usize) -> (Vec<usize>, Vec<usize>) {
        (0..leds).partition(|i| self.leds.iter().any(|l| usize::from(*l) == *i))
    }
}

/// Where each LED of a device lies on the canvas. With a block, its LEDs and the
/// rest each fill their own region.
pub fn led_places(
    layout: &LedLayout,
    region: Region,
    orientation: Orientation,
    block: Option<&Block>,
) -> Vec<(f32, f32)> {
    let Some(block) = block else {
        let all = (0..layout.len()).filter_map(|i| layout.normalized_pos(i));
        return all.map(|(x, y)| orientation.place(x, y, region)).collect();
    };
    let (apart, rest) = block.divide(layout.len());
    let mut places = vec![(0.0, 0.0); layout.len()];
    for (leds, region, orientation) in [
        (&apart, block.region, block.orientation),
        (&rest, region, orientation),
    ] {
        for (led, (x, y)) in leds.iter().zip(layout.normalized_within(leds)) {
            places[*led] = orientation.place(x, y, region);
        }
    }
    places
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
        let [r0, r90, r180, r270] = [0, 90, 180, 270].map(Rotation);
        // Where the device's top-left and top-right corners end up.
        let cases = [
            (r0, false, false, (0.0, 0.0), (1.0, 0.0)),
            (r90, false, false, (1.0, 0.0), (1.0, 1.0)),
            (r180, false, false, (1.0, 1.0), (0.0, 1.0)),
            (r270, false, false, (0.0, 1.0), (0.0, 0.0)),
            (r0, true, false, (1.0, 0.0), (0.0, 0.0)),
            (r90, true, false, (1.0, 1.0), (1.0, 0.0)),
            (r180, true, false, (0.0, 1.0), (1.0, 1.0)),
            (r270, true, false, (0.0, 0.0), (0.0, 1.0)),
            (r0, false, true, (0.0, 1.0), (1.0, 1.0)),
            (r90, false, true, (0.0, 0.0), (0.0, 1.0)),
            (r180, false, true, (1.0, 0.0), (0.0, 0.0)),
            (r270, false, true, (1.0, 1.0), (1.0, 0.0)),
            (r0, true, true, (1.0, 1.0), (0.0, 1.0)),
            (r90, true, true, (0.0, 1.0), (0.0, 0.0)),
            (r180, true, true, (0.0, 0.0), (1.0, 0.0)),
            (r270, true, true, (1.0, 0.0), (1.0, 1.0)),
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
            c.sample_places(&led_places(&strip, Region::FULL, o, None))
                .colors()
                .to_vec()
        };
        let (r, g) = (Rgb::RED, Rgb::GREEN);
        assert_eq!(sample(Rotation(90)), [r, r, g, g]);
        assert_eq!(sample(Rotation(270)), [g, g, r, r]);
        assert_eq!(
            c.sample_places(&led_places(
                &strip,
                Region::FULL,
                Orientation::default(),
                None
            )),
            c.sample_layout(&strip, Region::FULL)
        );
    }

    #[test]
    fn a_free_turn_keeps_the_shape_of_a_device() {
        let region = Region {
            x: 0.2,
            y: 0.3,
            w: 0.4,
            h: 0.1,
        };
        // In heights of the canvas, where both directions count the same.
        let at = |degrees, x, y| {
            let o = Orientation {
                rotation: Rotation(degrees),
                ..Orientation::default()
            };
            let (x, y) = o.place(x, y, region);
            (x * CANVAS_ASPECT, y)
        };
        let middle = (0.4 * CANVAS_ASPECT, 0.35);
        for degrees in 0..360 {
            let (cx, cy) = at(degrees, 0.5, 0.5);
            assert!((cx - middle.0).hypot(cy - middle.1) < 1e-5);
        }
        for degrees in (0..45).chain(315..360) {
            let (x, y) = at(degrees, 1.0, 0.5);
            assert!(((x - middle.0).hypot(y - middle.1) - 0.2 * CANVAS_ASPECT).abs() < 1e-5);
            let shown = (y - middle.1).atan2(x - middle.0).to_degrees();
            let turned = f32::from(degrees);
            let off = (shown - turned + 540.0).rem_euclid(360.0) - 180.0;
            assert!(off.abs() < 0.01, "{degrees}: {shown}");
        }
    }

    #[test]
    fn a_ring_turns_evenly() {
        // Round on the canvas.
        let region = Region {
            x: 0.1,
            y: 0.1,
            w: 0.2 / CANVAS_ASPECT,
            h: 0.2,
        };
        let at = |degrees| {
            let o = Orientation {
                rotation: Rotation(degrees),
                ..Orientation::default()
            };
            let (x, y) = o.place(0.5, 0.0, region);
            ((x - region.x) * CANVAS_ASPECT, y - region.y)
        };
        for degrees in 0..360 {
            let (sin, cos) = f32::from(degrees).to_radians().sin_cos();
            let (x, y) = at(degrees);
            assert!((x - 0.1 - 0.1 * sin).abs() + (y - 0.1 + 0.1 * cos).abs() < 1e-5);
        }
    }

    #[test]
    fn rotation_is_serialised_as_degrees() {
        let o: Orientation = serde_json::from_str(r#"{"rotation":270}"#).unwrap();
        assert_eq!(o.rotation, Rotation(270));
        assert_eq!(
            serde_json::to_string(&o).unwrap(),
            r#"{"rotation":270,"flip_x":false,"flip_y":false}"#
        );
        assert!(serde_json::from_str::<Orientation>(r#"{"rotation":45}"#).is_ok());
        assert!(serde_json::from_str::<Orientation>(r#"{"rotation":360}"#).is_err());
    }
}
