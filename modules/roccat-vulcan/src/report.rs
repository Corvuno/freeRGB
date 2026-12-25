// SPDX-License-Identifier: GPL-2.0-or-later
//! Pure report builders, byte for byte as `RoccatVulcanKeyboardController.cpp`.
use crate::devices::{Device, VULCAN_II_MINI, VULCAN_II_TKL_PRO};
use freergb_core::Rgb;

/// Firmware slots of the Vulcan II Mini (`roccat_vulcan_ii_mini_slot_map`).
const MINI_SLOTS: [u8; 69] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 19, 20, 21, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 42, 43, 45, 46, 48, 49, 50, 51, 52, 53, 54,
    55, 56, 57, 58, 59, 60, 61, 62, 64, 65, 66, 68, 70, 71, 72, 73, 74, 75, 76,
];

/// `SendMode` for direct mode: default speed and full brightness, no colours.
pub fn direct_mode(d: &Device) -> Vec<u8> {
    let len = d.wire.mode_len;
    let mut b = vec![0; len];
    b[0] = if d.wire.version == 1 { 0x0D } else { 0x11 };
    b[1] = len as u8;
    let mut at = 2;
    if len > 255 {
        b[2] = (len >> 8) as u8;
        at = 3;
    }
    b[at + 1] = 0x0B;
    b[at + 2] = 0x06;
    b[at + if d.wire.version == 1 { 4 } else { 3 }] = 0x45;
    match d.pid {
        VULCAN_II_MINI => {
            b[at] = 0x02;
            b[at + 4] = 0xFB;
        }
        VULCAN_II_TKL_PRO => {
            b[at] = 0x03;
            b[at + 4] = 0x0B;
            b[at + 5] = 0x01;
        }
        _ => {}
    }
    let sum: u16 = b[..len - 2].iter().map(|x| u16::from(*x)).sum();
    b[len - 2..].copy_from_slice(&sum.to_le_bytes());
    b
}

/// `EnableDirect(true)`.
pub fn enable_direct(d: &Device) -> &'static [u8] {
    if d.new_reports {
        &[0x0E, 0x05, 0x01, 0x00, 0x00]
    } else {
        &[0x15, 0x00, 0x01]
    }
}

/// `SendColors`: 65-byte output reports for the LED interface. `keys` pairs a
/// hardware LED id with its colour; `version` is firmware `(major, minor)`.
pub fn frame(
    d: &Device,
    version: (u8, u8),
    keys: impl Iterator<Item = (u8, Rgb)>,
) -> Vec<[u8; 65]> {
    let wire = d.wire;
    let mut packets = vec![[0u8; 65]; wire.frame_len.div_ceil(64)];
    for (i, p) in packets.iter_mut().enumerate() {
        if wire.version > 1 || i == 0 {
            p[1] = 0xA1;
            p[2] = i as u8 + 1;
        }
    }
    let len = wire.frame_len as u16;
    let header = if len > 255 { 4 } else { 3 };
    if header == 3 {
        packets[0][3] = len as u8;
    } else {
        let big_endian = d.pid != VULCAN_II_MINI && version.0 >= 1 && version.1 >= 16;
        let bytes = if big_endian {
            len.to_be_bytes()
        } else {
            len.to_le_bytes()
        };
        packets[0][3..5].copy_from_slice(&bytes);
    }
    let mut put = |offset: usize, value: u8| {
        // Protocol 1 streams through all packets; 2 repeats the header in each.
        let (packet, byte) = if wire.version == 1 {
            ((offset + header) / 64, (offset + header) % 64)
        } else {
            (offset / (64 - header), offset % (64 - header) + header)
        };
        if let Some(p) = packets.get_mut(packet) {
            p[byte + 1] = value;
        }
    };
    let keys: Vec<_> = keys.collect();
    let planar = (d.pid == VULCAN_II_TKL_PRO)
        .then(|| keys.iter().map(|k| usize::from(k.0) + 1).max().unwrap_or(0));
    for (id, c) in keys {
        let (red, step) = if let Some(leds) = planar {
            (usize::from(id), leds)
        } else {
            let led = if d.pid == VULCAN_II_MINI {
                match MINI_SLOTS.get(usize::from(id)) {
                    Some(slot) => usize::from(*slot),
                    None => continue,
                }
            } else {
                usize::from(id)
            };
            (
                led / wire.column * 3 * wire.column + led % wire.column,
                wire.column,
            )
        };
        put(red, c.r);
        put(red + step, c.g);
        put(red + 2 * step, c.b);
    }
    packets
}
