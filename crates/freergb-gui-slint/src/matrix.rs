//! The LED panel on every effect tile: a grid of small square lights on which
//! the effect plays.

use freergb_core::{Canvas, Rgb};
use slint::{Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

/// Distance from LED to LED in logical pixels.
const PITCH: f32 = 6.0;
/// The same on the large panel of the layout page.
const WIDE_PITCH: f32 = 8.0;
const PANEL: [f32; 3] = [13.0, 13.0, 16.0];
/// An LED without light stays faintly visible.
const UNLIT: [f32; 3] = [32.0, 32.0, 37.0];

/// How an LED with this light looks, on the tiles and on the drawn devices.
pub fn shown(light: Rgb) -> [f32; 3] {
    let light = light.to_array().map(f32::from);
    std::array::from_fn(|i| UNLIT[i] + light[i] * (255.0 - UNLIT[i]) / 255.0)
}

/// Size of an LED that takes `pitch` screen pixels with its gap.
fn lit(pitch: usize) -> usize {
    match pitch {
        0..=2 => pitch,
        _ => pitch - (pitch as f32 * 0.3).round().max(1.0) as usize,
    }
}

/// Share of every screen pixel inside the rounded corners of one LED.
fn led_shape(led: usize) -> Vec<f32> {
    let radius = led as f32 * 0.28;
    let half = led as f32 / 2.0;
    let edge = |v: usize| ((v as f32 + 0.5 - half).abs() - half + radius).max(0.0);
    (0..led * led)
        .map(|i| {
            let (x, y) = (edge(i % led), edge(i / led));
            (radius + 0.5 - x.hypot(y)).clamp(0.0, 1.0)
        })
        .collect()
}

/// Pixel art in rows of `width`, made of the same squares as the panels.
/// Pixels without a colour stay transparent.
pub fn picture<T>(
    width: usize,
    pitch: usize,
    art: &[T],
    color: impl Fn(&T) -> Option<[f32; 3]>,
) -> Image {
    let (width, pitch) = (width.max(1), pitch.max(1));
    let led = lit(pitch);
    let shape = led_shape(led);
    let line = width * pitch;
    let height = art.len() / width * pitch;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(line as u32, height as u32);
    let pixels = buffer.make_mut_slice();
    pixels.fill(Rgba8Pixel::new(0, 0, 0, 0));
    for (i, item) in art.iter().enumerate() {
        let Some([r, g, b]) = color(item).map(|c| c.map(|v| v as u8)) else {
            continue;
        };
        for (y, covers) in shape.chunks_exact(led).enumerate() {
            let at = (i / width * pitch + y) * line + i % width * pitch;
            for (pixel, cover) in pixels[at..at + led].iter_mut().zip(covers) {
                *pixel = Rgba8Pixel::new(r, g, b, (cover * 255.0) as u8);
            }
        }
    }
    Image::from_rgba8(buffer)
}

/// Placement of the LEDs on whole screen pixels, so that every one is equally
/// large and sharp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    width: usize,
    height: usize,
    pitch: usize,
    led: usize,
    pub columns: usize,
    pub rows: usize,
}

impl Matrix {
    /// For a tile of `width` x `height` screen pixels.
    pub fn new(width: usize, height: usize, scale: f32) -> Self {
        Self::with_pitch(width, height, PITCH * scale)
    }

    /// For the layout page.
    pub fn wide(width: usize, height: usize, scale: f32) -> Self {
        Self::with_pitch(width, height, WIDE_PITCH * scale)
    }

    fn with_pitch(width: usize, height: usize, pitch: f32) -> Self {
        let pitch = (pitch.round() as usize).max(3);
        let led = lit(pitch);
        let fitting = |size: usize| (size.saturating_sub(2 * pitch) / pitch).max(1);
        let (columns, rows) = (fitting(width), fitting(height));
        Self {
            width: width.max(columns * pitch),
            height: height.max(rows * pitch),
            pitch,
            led,
            columns,
            rows,
        }
    }

    /// Where the middle of an LED is on the panel (0..1).
    pub fn place(&self, column: usize, row: usize) -> (f32, f32) {
        let middle = |at: usize, count: usize, size: usize| {
            let start = (size - (count * self.pitch - (self.pitch - self.led))) / 2;
            (start as f32 + at as f32 * self.pitch as f32 + self.led as f32 / 2.0) / size as f32
        };
        (
            middle(column, self.columns, self.width),
            middle(row, self.rows, self.height),
        )
    }

    /// The panel with one LED per pixel of `lights`.
    pub fn image(&self, lights: &Canvas) -> Image {
        let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(self.width as u32, self.height as u32);
        let pixels = buffer.make_mut_slice();
        let panel = PANEL.map(|v| v as u8);
        pixels.fill(Rgb8Pixel::new(panel[0], panel[1], panel[2]));
        let gap = self.pitch - self.led;
        let start = |size: usize, count: usize| (size - (count * self.pitch - gap)) / 2;
        let left = start(self.width, self.columns);
        let top = start(self.height, self.rows);
        let shape = led_shape(self.led);
        for row in 0..self.rows {
            for column in 0..self.columns {
                let light = shown(lights.get(column, row).unwrap_or_default());
                let led: [f32; 3] = std::array::from_fn(|i| light[i] - PANEL[i]);
                for (y, line) in shape.chunks_exact(self.led).enumerate() {
                    let at = (top + row * self.pitch + y) * self.width + left + column * self.pitch;
                    for (pixel, cover) in pixels[at..at + self.led].iter_mut().zip(line) {
                        let [r, g, b] =
                            std::array::from_fn(|i| (PANEL[i] + led[i] * cover).round() as u8);
                        *pixel = Rgb8Pixel::new(r, g, b);
                    }
                }
            }
        }
        Image::from_rgb8(buffer)
    }
}

/// A slow wave between two colours, for effects whose code only the service has.
pub fn wave([from, to]: [Rgb; 2], seconds: f32, lights: &mut Canvas) {
    lights.paint(|x, y| {
        let share =
            0.5 + 0.5 * ((x * 0.9 + y * 0.25 - seconds * 0.16) * std::f32::consts::TAU).cos();
        from.lerp(to, share)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leds_are_equal_squares_with_dark_gaps_on_every_scale() {
        for (width, height, scale) in [(164, 66, 1.0), (205, 82, 1.25), (330, 132, 2.0)] {
            let matrix = Matrix::new(width, height, scale);
            let mut lights = Canvas::new(matrix.columns, matrix.rows);
            lights.paint(|_, _| Rgb::new(255, 255, 255));
            let picture = matrix.image(&lights).to_rgb8().unwrap();
            assert_eq!(
                (picture.width() as usize, picture.height() as usize),
                (width, height)
            );
            let middle = height / 2;
            let row = (middle.saturating_sub(matrix.pitch)..middle)
                .map(|y| &picture.as_slice()[y * width..(y + 1) * width])
                .max_by_key(|row| row.iter().filter(|p| p.r == 255).count())
                .unwrap();
            let runs: Vec<usize> = row
                .split(|p| p.r != 255)
                .map(<[Rgb8Pixel]>::len)
                .filter(|n| *n > 0)
                .collect();
            assert_eq!(runs, vec![matrix.led; matrix.columns], "{matrix:?}");
        }
    }

    #[test]
    fn pixel_art_is_transparent_around_the_device() {
        for pitch in [1, 2, 6] {
            let picture = picture(2, pitch, &[true, false], |on| on.then_some([200.0; 3]));
            let picture = picture.to_rgba8().unwrap();
            assert_eq!(picture.width() as usize, 2 * pitch);
            let line = &picture.as_slice()[pitch / 2 * 2 * pitch..][..2 * pitch];
            assert_eq!(line[pitch / 2].r, 200);
            assert!(line[pitch..].iter().all(|p| p.a == 0));
        }
    }

    #[test]
    fn dark_leds_stay_visible() {
        let matrix = Matrix::new(164, 66, 1.0);
        let picture = matrix.image(&Canvas::new(matrix.columns, matrix.rows));
        let picture = picture.to_rgb8().unwrap();
        assert!(picture.as_slice().iter().any(|p| p.r == 32));
        assert_eq!(picture.as_slice()[0].r, 13);
    }

    #[test]
    fn a_tiny_tile_still_has_an_led() {
        let matrix = Matrix::new(0, 0, 1.0);
        assert_eq!((matrix.columns, matrix.rows), (1, 1));
        matrix.image(&Canvas::new(1, 1));
    }
}
