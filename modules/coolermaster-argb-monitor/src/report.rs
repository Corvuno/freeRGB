// SPDX-License-Identifier: GPL-2.0-or-later
//! Direct-colour packets of upstream `CMMonitorController` (`SetSoftwareModeEnabled`, `SendDirect`).
//! Every packet is 65 bytes with report id 0. Upstream sends them with `hid_write` only, no read.
use freergb_core::Rgb;

pub const PACKET: usize = 65;
/// LEDs on the monitor's single strip (upstream `SetupZones`).
pub const LEDS: usize = 47;
/// Colour buffer sent in seven packets: 58 bytes in the first, 63 in each of the others.
pub const BUFFER: usize = 436;

/// upstream `SetSoftwareModeEnabled(value)`: `00 80 07 02 02 00 <value>`.
pub fn control(on: bool) -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1] = 0x80;
    b[2] = 0x07;
    b[3] = 0x02;
    b[4] = 0x02;
    b[6] = on as u8;
    b
}

/// upstream `SendDirect`: seven packets. The first has the header `07 02 02 01 80` and 58 colour bytes;
/// the others carry 63 colour bytes each. Index byte: 0..5 for the first six, then 0x86.
pub fn frame(colours: &[Rgb]) -> Vec<[u8; PACKET]> {
    let mut buf = [0u8; BUFFER];
    for (i, c) in colours.iter().enumerate().take(LEDS) {
        buf[i * 3] = c.r;
        buf[i * 3 + 1] = c.g;
        buf[i * 3 + 2] = c.b;
    }
    let mut out = Vec::with_capacity(7);
    let mut off = 0;
    for i in 0..7usize {
        let mut b = [0u8; PACKET];
        b[1] = if i < 6 { i as u8 } else { 0x86 };
        if i == 0 {
            b[2] = 0x07;
            b[3] = 0x02;
            b[4] = 0x02;
            b[5] = 0x01;
            b[6] = 0x80;
            b[7..PACKET].copy_from_slice(&buf[0..58]);
            off = 58;
        } else {
            b[2..PACKET].copy_from_slice(&buf[off..off + 63]);
            off += 63;
        }
        out.push(b);
    }
    out
}
