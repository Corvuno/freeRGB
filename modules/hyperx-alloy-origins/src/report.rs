// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

/// Keys in the device's LED list, upstream `zone_sizes`.
pub const LED_COUNT: usize = 107;
/// Upstream `skip_idx`: output positions that get a black colour, inserted in ascending order.
pub const SKIP_IDX: [usize; 19] = [
    23, 29, 41, 47, 59, 70, 71, 87, 88, 93, 99, 100, 102, 108, 113, 114, 120, 123, 124,
];
/// Upstream sends this many colour packets per frame.
pub const PACKETS: usize = 9;

/// upstream: `SendDirectInitialization`.
pub fn init() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[1] = 0x04;
    p[2] = 0xF2;
    p[9] = 0x09;
    p
}

/// Colour list with the skipped positions inserted as black, as upstream `SetLEDsDirect`.
pub fn expand(colors: &[Rgb]) -> Vec<Rgb> {
    let black = Rgb { r: 0, g: 0, b: 0 };
    let mut out = Vec::with_capacity(colors.len() + SKIP_IDX.len());
    let mut src = colors.iter();
    for pos in 0..colors.len() + SKIP_IDX.len() {
        if SKIP_IDX.contains(&pos) {
            out.push(black);
        } else {
            out.push(*src.next().unwrap_or(&black));
        }
    }
    out
}

/// upstream: `SendDirectColorPacket`. Up to 16 colours, `0x81` marker before each.
/// An empty slot sends one black colour, as upstream does.
pub fn color_packet(colors: &[Rgb]) -> [u8; 65] {
    let mut p = [0u8; 65];
    let n = colors.len().clamp(1, 16);
    for i in 0..n {
        let c = colors.get(i).copied().unwrap_or(Rgb { r: 0, g: 0, b: 0 });
        p[i * 4 + 1] = 0x81;
        p[i * 4 + 2] = c.r;
        p[i * 4 + 3] = c.g;
        p[i * 4 + 4] = c.b;
    }
    p
}

/// The nine colour packets of one frame, as upstream `SetLEDsDirect` builds them.
pub fn frame(colors: &[Rgb]) -> Vec<[u8; 65]> {
    let list = expand(colors);
    let mut out = Vec::with_capacity(PACKETS);
    let mut sent = 0usize;
    for _ in 0..PACKETS {
        let left = list.len() - sent;
        if left > 16 {
            out.push(color_packet(&list[sent..sent + 16]));
            sent += 16;
        } else if left > 0 {
            out.push(color_packet(&list[sent..sent + left]));
            sent += left;
        } else {
            out.push(color_packet(&[]));
        }
    }
    out
}
