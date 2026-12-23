// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX, SKIP_INDICES, ZONE_SIZE};
use freergb_core::Rgb;

/// Keys in the upstream zone (`zone_sizes`).
pub const LED_COUNT: usize = ZONE_SIZE;
/// Packets per frame, upstream `SetLEDsDirect`.
pub const PACKETS: usize = 9;

/// upstream: `SendDirectInitialization` (`0x00 0x04 0xF2`, rest zero), sent as a feature report.
pub fn init() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[1] = 0x04;
    p[2] = 0xF2;
    p
}

/// Packets of one frame, a literal port of upstream `SetLEDsDirect`.
/// Each slot is 4 bytes: marker 0x81, then R, G, B. Skipped slots carry black.
/// A packet is sent when it holds 16 slots or when the last colour is placed.
/// Empty packets are sent until 9 are out.
pub fn frame(colors: &[Rgb]) -> Vec<[u8; 65]> {
    let mut out: Vec<[u8; 65]> = Vec::with_capacity(PACKETS);
    let mut buf = [0u8; 65];
    let mut buf_idx = 1usize;
    let mut color_idx = 0usize;
    let mut skipped = 0usize;
    let mut skip_pos = 0usize;
    while color_idx < colors.len() {
        buf[buf_idx] = 0x81;
        if SKIP_INDICES[skip_pos] == color_idx + skipped {
            buf[buf_idx + 1] = 0;
            buf[buf_idx + 2] = 0;
            buf[buf_idx + 3] = 0;
            skip_pos += 1;
            if skip_pos >= SKIP_INDICES.len() {
                skip_pos = 0;
            }
            skipped += 1;
        } else {
            let c = colors[color_idx];
            buf[buf_idx + 1] = c.r;
            buf[buf_idx + 2] = c.g;
            buf[buf_idx + 3] = c.b;
            color_idx += 1;
        }
        buf_idx += 4;
        if buf_idx >= 65 || color_idx == colors.len() {
            out.push(buf);
            buf = [0u8; 65];
            buf_idx = 1;
        }
    }
    while out.len() < PACKETS {
        out.push([0u8; 65]);
    }
    out
}

/// Layout cells `(led index, x, y)` from the upstream matrix, 22 columns wide.
pub fn cells() -> Vec<(usize, u16, u16)> {
    let mut out = Vec::new();
    for (y, row) in MATRIX.iter().enumerate() {
        for (x, v) in row.iter().enumerate() {
            if let Some(idx) = v {
                out.push((*idx as usize, x as u16, y as u16));
            }
        }
    }
    out
}
