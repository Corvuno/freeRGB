// SPDX-License-Identifier: GPL-2.0-or-later
use crate::keys::COUGAR;
use freergb_core::Rgb;

const KEYS_PER_PACKET: usize = 14;
/// Zone mode byte, mode address, red address and brightness address
/// (`DIRECT_MODE` upstream) for bottom, wheel and logo.
const ZONES: [(u8, u8, u8, u8); 3] = [
    (0x01, 0x77, 0x79, 0x78),
    (0x00, 0x55, 0x57, 0x56),
    (0x00, 0xe6, 0xe8, 0xe7),
];

/// `CougarKeyboardController::SetLedsDirect`. As upstream, the last report
/// keeps the previous report's bytes past its final key.
pub fn keyboard(colors: &[Rgb]) -> Vec<[u8; 65]> {
    let mut p = [0; 65];
    p[..9].copy_from_slice(&[0x00, 0x14, 0x2c, 0x0b, 0x00, 0xff, 0x64, 0x00, 0x01]);
    let keys: Vec<_> = COUGAR.iter().zip(colors).collect();
    let count = keys.len().div_ceil(KEYS_PER_PACKET);
    keys.chunks(KEYS_PER_PACKET)
        .enumerate()
        .map(|(n, chunk)| {
            // upstream: 1 first, 2 in between, 3 for the last report
            if n + 1 == count {
                p[8] = 3;
            } else if n > 0 {
                p[8] = 2;
            }
            for (i, (&(code, ..), c)) in chunk.iter().enumerate() {
                p[9 + i * 4..13 + i * 4].copy_from_slice(&[code, c.r, c.g, c.b]);
            }
            p
        })
        .collect()
}

fn mouse_packet(mode_byte: u8, address: u8, value: u8) -> [u8; 9] {
    [0, 0xc4, 0x0f, 0, address, mode_byte, value, 0, 0]
}

/// `ActivateMode(zone, DIRECT_MODE_VALUE)`.
pub fn mouse_direct_mode(zone: usize) -> [u8; 9] {
    let (byte, mode, ..) = ZONES[zone];
    mouse_packet(byte, mode, 0x01)
}

/// `SetDirect`: red, green, blue, then full brightness.
pub fn mouse_colour(zone: usize, c: Rgb) -> [[u8; 9]; 4] {
    let (byte, _, red, brightness) = ZONES[zone];
    [
        mouse_packet(byte, red, c.r),
        mouse_packet(byte, red + 1, c.g),
        mouse_packet(byte, red + 2, c.b),
        mouse_packet(byte, brightness, 0xff),
    ]
}
