// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

/// Keys in the upstream zone: `HYPERX_EVE_1800_ZONE_COUNT` in `RGBController_HyperXEve1800.cpp`.
pub const LED_COUNT: usize = 10;

/// upstream: `SendDirectInitialization`, written with `hid_write` (not a feature report).
pub fn init() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[0] = 0x44;
    p[1] = 0x01;
    p[2] = 0x04;
    p
}

/// upstream: `SendDirectColorPacket`. Colour `i` at bytes `4+3i..=6+3i`, RGB order.
/// Bytes 0..4 are the header `0x44 0x02 0x00 0x00`.
pub fn color_packet(colors: &[Rgb]) -> [u8; 65] {
    let mut p = [0u8; 65];
    p[0] = 0x44;
    p[1] = 0x02;
    for (i, c) in colors.iter().enumerate() {
        p[4 + i * 3] = c.r;
        p[4 + i * 3 + 1] = c.g;
        p[4 + i * 3 + 2] = c.b;
    }
    p
}

/// Packets of one frame, upstream `SetLEDsDirect`: the init write, then one colour packet
/// with all colours.
pub fn frame(colors: &[Rgb]) -> Vec<[u8; 65]> {
    vec![init(), color_packet(colors)]
}
