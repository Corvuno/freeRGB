// SPDX-License-Identifier: GPL-2.0-or-later AND MIT
//! Port of `rgb2hsv` from OpenRGB's `qt/hsv.cpp`:
//!
//! RGB <--> HSV conversion in integer arithmetics, to be used on Windows.
//! Copyright (c) 2013 Martin Mitas
//!
//! Permission is hereby granted, free of charge, to any person obtaining
//! a copy of this software and associated documentation files (the "Software"),
//! to deal in the Software without restriction, including without limitation
//! the rights to use, copy, modify, merge, publish, distribute, sublicense,
//! and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
//! THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
//! FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! IN THE SOFTWARE.
use freergb_core::Rgb;

/// The colour as the keyboards take it: hue, saturation and value, 0 to 255.
pub fn from_rgb(color: Rgb) -> [u8; 3] {
    let [r, g, b] = [color.r, color.g, color.b].map(i32::from);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if delta == 0 {
        return [0, 0, color.r];
    }
    let mut hue = if r == max {
        (g - b) * 60 / delta
    } else if g == max {
        (b - r) * 60 / delta + 120
    } else {
        (r - g) * 60 / delta + 240
    };
    if hue < 0 {
        hue += 360;
    }
    let saturation = (256 * delta - 8) / max;
    [
        (hue as f32 * (256.0 / 360.0)) as u8,
        saturation as u8,
        max as u8,
    ]
}
