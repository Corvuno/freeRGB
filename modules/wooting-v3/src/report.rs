// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX_3PAD, MATRIX_60, MATRIX_80HE, MATRIX_FULL, MATRIX_TKL};
use freergb_core::Rgb;

/// upstream `wooting_usb_send_feature(WOOTING_COLOR_INIT_COMMAND, 0, 0, 0, 0)`, 8 bytes.
pub fn init_feature() -> [u8; 8] {
    [0x00, 0xD0, 0xDA, 33, 0, 0, 0, 0]
}

/// Framebuffer slots, upstream `WOOTING_RGB_ROWS * WOOTING_RGB_COLUMNS` (6 x 21).
pub const FRAMEBUFFER: usize = 126;
/// Report length, upstream `WOOTING_TWO_REPORT_SIZE`.
pub const REPORT_LEN: usize = 2046;

/// upstream: `RGB32ToRGBcolor16` (R5 G6 B5). The OpenRGB colour is 0x00BBGGRR.
pub fn rgb565(c: Rgb) -> u16 {
    (((c.r & 0xF8) as u16) << 8) | (((c.g & 0xFC) as u16) << 3) | ((c.b >> 3) as u16)
}

/// Key cells `(framebuffer index, x, y)`.
pub type Cells = Vec<(usize, u16, u16)>;

/// Key cells `(framebuffer index, x, y)` in LED order (row-major, without empty cells).
/// The LED list of upstream `RGBController_WootingKeyboard` is built the same way.
pub fn cells(pid: u16) -> Option<(Cells, u16, u16)> {
    fn collect<const W: usize, const H: usize>(m: &[[Option<u8>; W]; H]) -> Cells {
        let mut out = Vec::new();
        for (y, row) in m.iter().enumerate() {
            for (x, v) in row.iter().enumerate() {
                if let Some(idx) = v {
                    out.push((*idx as usize, x as u16, y as u16));
                }
            }
        }
        out
    }
    let (c, w, h) = match pid & 0xFFF0 {
        0x1100 => (collect(&MATRIX_TKL), 17, 6),
        0x1400 => (collect(&MATRIX_80HE), 17, 6),
        0x1300 | 0x1310 | 0x1320 | 0x1340 => (collect(&MATRIX_60), 14, 5),
        0x1510 => (collect(&MATRIX_3PAD), 7, 5),
        0x1200 | 0x1210 | 0x1220 | 0x1230 => (collect(&MATRIX_FULL), 21, 6),
        _ => return None,
    };
    Some((c, w, h))
}

/// upstream `WootingV3KeyboardController::SendDirect`: buffer `0x04 0xD1 0xDA 0x0B`, then 2 bytes per
/// framebuffer slot, little-endian R5G6B5, rest zero. Slots no key uses stay black.
pub fn frame(colors: &[Rgb], slots: &[usize]) -> [u8; REPORT_LEN] {
    let mut fb = [Rgb { r: 0, g: 0, b: 0 }; FRAMEBUFFER];
    for (i, slot) in slots.iter().enumerate() {
        fb[*slot] = colors[i];
    }
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = 4;
    buf[1] = 0xD1;
    buf[2] = 0xDA;
    buf[3] = 0x0B;
    for (i, c) in fb.iter().enumerate() {
        let v = rgb565(*c);
        buf[4 + i * 2] = (v & 0xFF) as u8;
        buf[4 + i * 2 + 1] = (v >> 8) as u8;
    }
    buf
}
