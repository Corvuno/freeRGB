// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX_60, MATRIX_65};
use freergb_core::Rgb;

/// Colours per packet, upstream `SendDirectColorPacket`.
pub const PER_PACKET: usize = 16;

/// Byte 9 of the init report. Upstream `SendDirectInitialization` uses 0x05 here,
/// not the 0x09 of the plain Alloy Origins.
pub fn init() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[1] = 0x04;
    p[2] = 0xF2;
    p[9] = 0x05;
    p
}

/// upstream: `SendDirectColorPacket`. Colour `i` at bytes `i*4+1..=i*4+4`: marker 0x81, R, G, B.
pub fn color_packet(colors: &[Rgb]) -> [u8; 65] {
    let mut p = [0u8; 65];
    for (i, c) in colors.iter().take(PER_PACKET).enumerate() {
        p[i * 4 + 1] = 0x81;
        p[i * 4 + 2] = c.r;
        p[i * 4 + 3] = c.g;
        p[i * 4 + 4] = c.b;
    }
    p
}

/// The colour packets of one frame, upstream `SetLEDsDirect`: 16 colours per packet, in order.
/// A 71-key frame gives 5 packets (16,16,16,16,7); a 77-key frame gives 5 (16,16,16,16,13).
pub fn frame(colors: &[Rgb]) -> Vec<[u8; 65]> {
    colors.chunks(PER_PACKET).map(color_packet).collect()
}

/// Layout of one model: LED count (`matrix max + 1`) and key cells `(led index, x, y)`.
pub struct Layout {
    pub led_count: usize,
    pub cells: Vec<(usize, u16, u16)>,
}

fn cells<const W: usize>(m: &[[Option<u8>; W]; 5]) -> Vec<(usize, u16, u16)> {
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

/// Layout for a USB product id, or None when the product is not one of the three models.
/// Keys without a matrix cell (LED index 0 and the unused slots) are placed in rows below
/// the grid, wrapping at the grid width, so the layout keeps the matrix width.
pub fn layout(pid: u16) -> Option<Layout> {
    let (led_count, width, grid) = match pid {
        0x1734 | 0x0C8E => (71, 14usize, cells(&MATRIX_60)),
        0x038F => (77, 15usize, cells(&MATRIX_65)),
        _ => return None,
    };
    let mut present = vec![false; led_count];
    for (idx, _, _) in &grid {
        present[*idx] = true;
    }
    let mut all = grid;
    let unplaced = (0..led_count).filter(|idx| !present[*idx]);
    for (k, idx) in unplaced.enumerate() {
        all.push((idx, (k % width) as u16, (5 + k / width) as u16));
    }
    Some(Layout {
        led_count,
        cells: all,
    })
}
