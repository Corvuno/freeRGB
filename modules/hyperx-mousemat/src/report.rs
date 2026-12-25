// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX mousemat direct frame, upstream HyperXMousematController::SendDirect.
//! Three 65-byte feature reports: a setup report (`04 F2 .. 02` at offset 9),
//! then two reports of 16 LEDs each, every LED written as `81 R G B`.

use freergb_core::Rgb;

pub const REPORT_LEN: usize = 65;

pub fn setup() -> Vec<u8> {
    let mut b = vec![0u8; REPORT_LEN];
    b[0x01] = 0x04;
    b[0x02] = 0xF2;
    b[0x09] = 0x02;
    b
}

/// One report carrying the 16 colours `colors[offset..offset + 16]`.
pub fn colours(colors: &[Rgb]) -> Vec<u8> {
    let mut b = vec![0u8; REPORT_LEN];
    for (i, c) in colors.iter().take(16).enumerate() {
        b[i * 4 + 1] = 0x81;
        b[i * 4 + 2] = c.r;
        b[i * 4 + 3] = c.g;
        b[i * 4 + 4] = c.b;
    }
    b
}

/// The three reports of one frame; `colors` is the 32-slot array upstream reads.
pub fn frame(colors: &[Rgb]) -> Vec<Vec<u8>> {
    let mut slots = [Rgb { r: 0, g: 0, b: 0 }; 32];
    for (i, c) in colors.iter().take(32).enumerate() {
        slots[i] = *c;
    }
    vec![setup(), colours(&slots[0..16]), colours(&slots[16..32])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_report_bytes() {
        let s = setup();
        assert_eq!(s.len(), 65);
        assert_eq!(&s[..10], [0, 4, 0xF2, 0, 0, 0, 0, 0, 0, 2]);
    }

    #[test]
    fn colour_reports_place_leds_at_stride_four() {
        let mut c = vec![Rgb { r: 0, g: 0, b: 0 }; 32];
        c[0] = Rgb { r: 1, g: 2, b: 3 };
        c[16] = Rgb { r: 9, g: 8, b: 7 };
        let f = frame(&c);
        assert_eq!(f.len(), 3);
        assert_eq!(&f[1][1..5], [0x81, 1, 2, 3]);
        assert_eq!(&f[2][1..5], [0x81, 9, 8, 7]);
        assert_eq!(f[1][61], 0x81);
    }
}
