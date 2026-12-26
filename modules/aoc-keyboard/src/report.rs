// SPDX-License-Identifier: GPL-2.0-or-later
use crate::keys::GK500;
use freergb_core::Rgb;

pub const START: u8 = 0x21;
pub const END: u8 = 0x22;
const SLOTS: usize = 120;

/// `SendStartPacket` / `SendEndPacket`.
pub fn marker(command: u8) -> [u8; 64] {
    let mut p = [0; 64];
    p[0] = 0x09;
    p[1] = command;
    p
}

/// `SendCustomPacket`: all reds, all greens, all blues, indexed by key value.
pub fn colours(colors: &[Rgb]) -> [u8; 1 + 3 * SLOTS] {
    let mut p = [0; 1 + 3 * SLOTS];
    p[0] = 0x20;
    for (&(value, ..), c) in GK500.iter().zip(colors) {
        let slot = usize::from(value);
        p[1 + slot] = c.r;
        p[1 + SLOTS + slot] = c.g;
        p[1 + 2 * SLOTS + slot] = c.b;
    }
    p
}
