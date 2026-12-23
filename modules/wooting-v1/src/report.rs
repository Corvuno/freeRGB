// SPDX-License-Identifier: GPL-2.0-or-later
use crate::led_index_table::RGB_LED_INDEX;
use crate::matrix_table::{MATRIX_FULL, MATRIX_TKL};
use freergb_core::Rgb;

/// Framebuffer slots, upstream `WOOTING_RGB_ROWS * WOOTING_RGB_COLUMNS` (6 x 21).
pub const FRAMEBUFFER: usize = 126;
/// upstream `WOOTING_REPORT_SIZE`.
pub const REPORT_SIZE: usize = 129;
/// upstream `RGB_RAW_BUFFER_SIZE`: one part holds 24 keys as R, G and B planes.
pub const RAW_BUFFER: usize = 96;
/// upstream `WOOTING_TWO_KEY_CODE_LIMIT`. The constructor always sets this limit, so part 4 is always sent.
pub const KEY_CODE_LIMIT: u32 = 116;

/// upstream `pwm_mem_map`.
const PWM_MEM_MAP: [u8; 48] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x30, 0x31, 0x32, 0x33,
    0x34, 0x35, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x68, 0x69,
    0x6A, 0x6B, 0x6C, 0x6D, 0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9D,
];

/// upstream `getCrc16ccitt`: CRC-16/XMODEM (poly 0x1021, init 0, MSB first).
pub fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for b in data {
        crc ^= (*b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// upstream `WootingV1KeyboardController` constructor -> `SendInitialize()`: feature report 33, then 50 ms.
pub fn init_feature() -> [u8; 8] {
    [0x00, 0xD0, 0xDA, 33, 0, 0, 0, 0]
}

/// Parts in send order: (slave number, register start), as upstream `wooting_usb_send_buffer`.
pub const PARTS: [(u8, u8); 5] = [(0, 0), (0, 96), (1, 0), (1, 96), (2, 0)];

/// Key cells `(framebuffer index, x, y)`.
pub type Cells = Vec<(usize, u16, u16)>;

/// Key cells `(framebuffer index, x, y)` in LED order (row-major, without empty cells).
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
    match pid {
        0xFF01 => Some((collect(&MATRIX_TKL), 17, 6)),
        0xFF02 => Some((collect(&MATRIX_FULL), 21, 6)),
        _ => None,
    }
}

/// upstream `WootingV1KeyboardController::SendDirect`: fill five raw buffers from the framebuffer,
/// then one 129-byte report per part with a CRC16 trailer (little-endian, over bytes 0..127).
/// Colours are plain 8-bit RGB. Unused cells and LEDs above the key code limit are skipped.
pub fn frame(colors: &[Rgb], slots: &[usize]) -> [[u8; REPORT_SIZE]; 5] {
    let mut fb = [Rgb { r: 0, g: 0, b: 0 }; FRAMEBUFFER];
    for (i, slot) in slots.iter().enumerate() {
        fb[*slot] = colors[i];
    }
    let mut raw = [[0u8; RAW_BUFFER]; 5];
    for (index, c) in fb.iter().enumerate() {
        let led = RGB_LED_INDEX[index / 21][index % 21];
        // upstream stores the value in an unsigned char: u32::MAX becomes 255, above the limit
        let led = led as u8 as u32;
        if led > KEY_CODE_LIMIT {
            continue;
        }
        let part = match led {
            96.. => 4,
            72..=95 => 3,
            48..=71 => 2,
            24..=47 => 1,
            _ => 0,
        };
        let idx = PWM_MEM_MAP[(led % 24) as usize] as usize;
        raw[part][idx] = c.r;
        raw[part][idx + 0x10] = c.g;
        raw[part][idx + 0x20] = c.b;
    }
    let mut out = [[0u8; REPORT_SIZE]; 5];
    for (p, (slave, reg)) in PARTS.iter().enumerate() {
        let r = &mut out[p];
        r[0] = 0;
        r[1] = 0xD0;
        r[2] = 0xDA;
        r[3] = 11;
        r[4] = *slave;
        r[5] = *reg;
        r[6..6 + RAW_BUFFER].copy_from_slice(&raw[p]);
        let crc = crc16_ccitt(&r[..REPORT_SIZE - 2]);
        r[127] = (crc & 0xFF) as u8;
        r[128] = (crc >> 8) as u8;
    }
    out
}
