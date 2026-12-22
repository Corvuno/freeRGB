//! A small, downscaled picture of the screen for ambience effects.

use crate::color::Rgb;

/// Highest channel value still counted as part of a black bar.
const BLACK_LEVEL: u8 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScreenFrame {
    pub width: usize,
    pub height: usize,
    /// Row-major, `width * height` pixels.
    pub pixels: Vec<Rgb>,
}

impl ScreenFrame {
    /// Box-filters a tightly packed RGBA image (`src_w * src_h * 4` bytes) down
    /// to `width x height`.
    pub fn downscale_rgba(
        rgba: &[u8],
        src_w: usize,
        src_h: usize,
        width: usize,
        height: usize,
    ) -> Self {
        Self::downscale(rgba, src_w, src_h, src_w * 4, false, width, height)
    }

    /// Like [`Self::downscale_rgba`] for images whose rows start every `stride`
    /// bytes (padded GPU buffers, or a rectangle inside a larger image), in
    /// RGBA or BGRA order. Every output pixel is the mean of at most about
    /// 8 x 8 samples of its source block, so large screens cost little more
    /// than small ones.
    pub fn downscale(
        data: &[u8],
        src_w: usize,
        src_h: usize,
        stride: usize,
        bgra: bool,
        width: usize,
        height: usize,
    ) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let needed = match (src_w, src_h) {
            (0, _) | (_, 0) => None,
            _ => (src_h - 1)
                .checked_mul(stride)
                .and_then(|n| n.checked_add(src_w * 4)),
        };
        if needed.is_none_or(|n| stride < src_w * 4 || data.len() < n) {
            return Self {
                width,
                height,
                pixels: vec![Rgb::BLACK; width * height],
            };
        }
        let mut pixels = Vec::with_capacity(width * height);
        for oy in 0..height {
            let y0 = oy * src_h / height;
            let y1 = ((oy + 1) * src_h / height).max(y0 + 1);
            let step_y = ((y1 - y0) / 8).max(1);
            for ox in 0..width {
                let x0 = ox * src_w / width;
                let x1 = ((ox + 1) * src_w / width).max(x0 + 1);
                let step_x = ((x1 - x0) / 8).max(1);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for y in (y0..y1).step_by(step_y) {
                    let row = y * stride;
                    for x in (x0..x1).step_by(step_x) {
                        let i = row + x * 4;
                        let px = &data[i..i + 3];
                        r += u32::from(px[0]);
                        g += u32::from(px[1]);
                        b += u32::from(px[2]);
                        n += 1;
                    }
                }
                let n = n.max(1);
                if bgra {
                    std::mem::swap(&mut r, &mut b);
                }
                pixels.push(Rgb::new((r / n) as u8, (g / n) as u8, (b / n) as u8));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Removes letterbox and pillarbox bars and stretches the picture back over
    /// the whole frame. Bars must be near-black on both opposite sides and cover
    /// at most 3/8 of the frame each, so dark scenes are left alone.
    pub fn without_black_bars(self) -> Self {
        let (w, h) = (self.width, self.height);
        if w == 0 || h == 0 || self.pixels.len() != w * h {
            return self;
        }
        let dark = |x: usize, y: usize| {
            let c = self.pixels[y * w + x];
            c.r.max(c.g).max(c.b) <= BLACK_LEVEL
        };
        let row = |y: usize| (0..w).all(|x| dark(x, y));
        let column = |x: usize| (0..h).all(|y| dark(x, y));
        let bar = |len: usize, is_dark: &dyn Fn(usize) -> bool| {
            let first = (0..len).take_while(|&i| is_dark(i)).count();
            let last = (0..len).rev().take_while(|&i| is_dark(i)).count();
            let both = first.min(last);
            if both * 8 > len * 3 {
                0
            } else {
                both
            }
        };
        let (cut_x, cut_y) = (bar(w, &column), bar(h, &row));
        if cut_x == 0 && cut_y == 0 {
            return self;
        }
        let (inner_w, inner_h) = (w - 2 * cut_x, h - 2 * cut_y);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let sy = cut_y + (2 * y + 1) * inner_h / (2 * h);
            for x in 0..w {
                let sx = cut_x + (2 * x + 1) * inner_w / (2 * w);
                pixels.push(self.pixels[sy * w + sx]);
            }
        }
        Self {
            width: w,
            height: h,
            pixels,
        }
    }

    /// Nearest pixel at normalised coordinates `0..=1`.
    pub fn sample(&self, xn: f32, yn: f32) -> Rgb {
        if self.pixels.is_empty() {
            return Rgb::BLACK;
        }
        let x = ((xn.clamp(0.0, 1.0) * self.width as f32) as usize).min(self.width - 1);
        let y = ((yn.clamp(0.0, 1.0) * self.height as f32) as usize).min(self.height - 1);
        self.pixels[y * self.width + x]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_averages_blocks() {
        // 4x2 image: left half red, right half blue.
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
        let f = ScreenFrame::downscale_rgba(&rgba, 4, 2, 2, 1);
        assert_eq!(f.pixels, vec![Rgb::RED, Rgb::BLUE]);
        let mixed = ScreenFrame::downscale_rgba(&rgba, 4, 2, 1, 1);
        assert_eq!(mixed.pixels, vec![Rgb::new(127, 0, 127)]);
        assert_eq!(f.sample(0.1, 0.5), Rgb::RED);
        assert_eq!(f.sample(0.9, 0.5), Rgb::BLUE);
    }

    #[test]
    fn bad_input_gives_black_frame() {
        let f = ScreenFrame::downscale_rgba(&[1, 2, 3], 4, 4, 2, 2);
        assert_eq!(f.pixels, vec![Rgb::BLACK; 4]);
        assert_eq!(ScreenFrame::default().sample(0.5, 0.5), Rgb::BLACK);
    }

    #[test]
    fn stride_and_bgra_are_honoured() {
        // 2x2 rectangle inside rows of 3 pixels, BGRA.
        let row = [1, 2, 3, 255, 1, 2, 3, 255, 9, 9, 9, 255];
        let data = [row, row].concat();
        let f = ScreenFrame::downscale(&data, 2, 2, 12, true, 1, 1);
        assert_eq!(f.pixels, vec![Rgb::new(3, 2, 1)]);
        let short = ScreenFrame::downscale(&data[..10], 2, 2, 12, true, 1, 1);
        assert_eq!(short.pixels, vec![Rgb::BLACK]);
    }

    fn frame(width: usize, height: usize, f: impl Fn(usize, usize) -> Rgb) -> ScreenFrame {
        ScreenFrame {
            width,
            height,
            pixels: (0..width * height)
                .map(|i| f(i % width, i / width))
                .collect(),
        }
    }

    #[test]
    fn letterbox_and_pillarbox_are_removed() {
        let boxed = frame(16, 16, |x, y| {
            if (2..14).contains(&x) && (4..12).contains(&y) {
                Rgb::RED
            } else {
                Rgb::new(5, 5, 5)
            }
        });
        let cut = boxed.without_black_bars();
        assert_eq!(cut.pixels, vec![Rgb::RED; 256]);
    }

    #[test]
    fn dark_scenes_and_one_sided_bars_are_kept() {
        let black = frame(16, 16, |_, _| Rgb::BLACK);
        assert_eq!(black.clone().without_black_bars(), black);
        let taskbar = frame(16, 16, |_, y| if y < 4 { Rgb::BLACK } else { Rgb::RED });
        assert_eq!(taskbar.clone().without_black_bars(), taskbar);
        let dot = frame(16, 16, |x, y| {
            if (7..9).contains(&x) && (7..9).contains(&y) {
                Rgb::RED
            } else {
                Rgb::BLACK
            }
        });
        assert_eq!(dot.clone().without_black_bars(), dot);
    }
}
