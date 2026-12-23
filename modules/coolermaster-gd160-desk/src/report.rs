// SPDX-License-Identifier: GPL-2.0-or-later
//! Direct-colour packets of upstream `CMGD160Controller` (`SetControlMode`, `SendColorData` with
//! command 0x07). Every packet is 65 bytes with report id 0. Upstream sends them with `hid_write` only.
use freergb_core::Rgb;

pub const PACKET: usize = 65;
/// LEDs on each side of the desk (upstream `CM_GD160_LEDS_PER_SIDE`).
pub const PER_SIDE: usize = 96;
/// Colour buffer for one side: 58 bytes in the first packet, 63 in each of the six others.
pub const SIDE_BUFFER: usize = 436;

/// upstream `SetControlMode(true)`: one packet per side, `00 80 07 02 <side> 00 01`.
pub fn control(on: bool) -> [[u8; PACKET]; 2] {
    [1u8, 2].map(|side| {
        let mut b = [0u8; PACKET];
        b[1] = 0x80;
        b[2] = 0x07;
        b[3] = 0x02;
        b[4] = side;
        b[6] = on as u8;
        b
    })
}

/// upstream `SendColorData(colors, 0x07, 0x01, 0xFF, true)`: front side (1) then back side (2), each in seven
/// packets. The first packet has the header `07 02 <side> 01 FF` and 58 colour bytes. The others carry 63 bytes.
/// Index bytes are 0..5, then 0x86. LEDs 0..95 are the front, 96..191 the back.
pub fn frame(colours: &[Rgb]) -> Vec<[u8; PACKET]> {
    let mut buf = vec![0u8; 2 * SIDE_BUFFER];
    for (i, c) in colours.iter().enumerate().take(2 * PER_SIDE) {
        let side = i / PER_SIDE;
        let offset = side * SIDE_BUFFER + (i % PER_SIDE) * 3;
        buf[offset] = c.r;
        buf[offset + 1] = c.g;
        buf[offset + 2] = c.b;
    }
    let mut out = Vec::with_capacity(14);
    for side in 1..=2u8 {
        let mut off = (side as usize - 1) * SIDE_BUFFER;
        for packet in 0..7usize {
            let mut b = [0u8; PACKET];
            b[1] = if packet < 6 { packet as u8 } else { 0x86 };
            if packet == 0 {
                b[2] = 0x07;
                b[3] = 0x02;
                b[4] = side;
                b[5] = 0x01;
                b[6] = 0xFF;
                b[7..PACKET].copy_from_slice(&buf[off..off + 58]);
                off += 58;
            } else {
                b[2..PACKET].copy_from_slice(&buf[off..off + 63]);
                off += 63;
            }
            out.push(b);
        }
    }
    out
}
