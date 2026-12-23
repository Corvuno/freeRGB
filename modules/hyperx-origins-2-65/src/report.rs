// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX, ZONE_SIZE};
use freergb_core::Rgb;

/// Keys in the upstream zone (`zone_sizes`).
pub const LED_COUNT: usize = ZONE_SIZE;
/// Colours per packet, upstream `SendDirectColorPacket` (max 20).
pub const PER_PACKET: usize = 20;
/// Packets per frame, upstream `SetLEDsDirect` (`pkt_idx < 4`).
pub const PACKETS: usize = 4;

/// upstream: `SendDirectInitialization` (`0x44 0x01 0x04 0x00`), written with `hid_write`.
pub fn init() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[0] = 0x44;
    p[1] = 0x01;
    p[2] = 0x04;
    p
}

/// upstream: `SendDirectColorPacket`. Header `0x44 0x02 seq 0x00`, RGB per colour from byte 4.
pub fn color_packet(colors: &[Rgb], seq: u8) -> [u8; 65] {
    let mut p = [0u8; 65];
    p[0] = 0x44;
    p[1] = 0x02;
    p[2] = seq;
    for (i, c) in colors.iter().take(PER_PACKET).enumerate() {
        p[4 + i * 3] = c.r;
        p[4 + i * 3 + 1] = c.g;
        p[4 + i * 3 + 2] = c.b;
    }
    p
}

/// Packets of one frame, a literal port of upstream `SetLEDsDirect`: 4 packets with
/// sequence numbers 0..3. When nothing is left, upstream sends one black colour.
pub fn frame(colors: &[Rgb]) -> Vec<[u8; 65]> {
    let black = Rgb { r: 0, g: 0, b: 0 };
    let mut out = Vec::with_capacity(PACKETS);
    let mut sent = 0usize;
    for seq in 0..PACKETS {
        let left = colors.len() - sent;
        if left > PER_PACKET {
            out.push(color_packet(&colors[sent..sent + PER_PACKET], seq as u8));
            sent += PER_PACKET;
        } else if left > 0 {
            out.push(color_packet(&colors[sent..], seq as u8));
            sent = colors.len();
        } else {
            out.push(color_packet(&[black], seq as u8));
        }
    }
    out
}

/// Layout cells `(led index, x, y)` from the upstream matrix, 15 columns wide.
/// Keys without a matrix cell wrap in rows below the grid at the grid width.
pub fn cells() -> Vec<(usize, u16, u16)> {
    let mut out = Vec::new();
    let mut present = [false; LED_COUNT];
    for (y, row) in MATRIX.iter().enumerate() {
        for (x, v) in row.iter().enumerate() {
            if let Some(idx) = v {
                out.push((*idx as usize, x as u16, y as u16));
                present[*idx as usize] = true;
            }
        }
    }
    let unplaced = (0..LED_COUNT).filter(|i| !present[*i]);
    for (k, idx) in unplaced.enumerate() {
        out.push((idx, (k % 15) as u16, (5 + k / 15) as u16));
    }
    out
}
