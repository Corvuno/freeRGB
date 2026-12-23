//! The LED panel on every effect tile: a grid of small square lights on which
//! the effect plays.

use freergb_core::{Canvas, Rgb};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

/// Distance from LED to LED in logical pixels.
const PITCH: f32 = 6.0;
const PANEL: [f32; 3] = [13.0, 13.0, 16.0];
/// An LED without light stays faintly visible.
const UNLIT: [f32; 3] = [32.0, 32.0, 37.0];

/// How an LED with this light looks, on the tiles and on the drawn devices.
pub fn shown(light: Rgb) -> [f32; 3] {
    let light = light.to_array().map(f32::from);
    std::array::from_fn(|i| UNLIT[i] + light[i] * (255.0 - UNLIT[i]) / 255.0)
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
        let pitch = ((PITCH * scale).round() as usize).max(3);
        let led = pitch - (pitch as f32 * 0.3).round().max(1.0) as usize;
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

    /// Share of every pixel inside the rounded corners of one LED.
    fn led_shape(&self) -> Vec<f32> {
        let radius = self.led as f32 * 0.28;
        let half = self.led as f32 / 2.0;
        let edge = |v: usize| ((v as f32 + 0.5 - half).abs() - half + radius).max(0.0);
        (0..self.led * self.led)
            .map(|i| {
                let (x, y) = (edge(i % self.led), edge(i / self.led));
                (radius + 0.5 - x.hypot(y)).clamp(0.0, 1.0)
            })
            .collect()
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
        let shape = self.led_shape();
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
