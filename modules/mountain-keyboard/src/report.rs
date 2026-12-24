// SPDX-License-Identifier: GPL-2.0-or-later
//! Everest colour packets, byte for byte as in `MountainKeyboardController.cpp`.
use crate::layout_table::{Entry, EDGES, KEYS};
use freergb_core::Rgb;

pub const REPORT_LEN: usize = 65;
const HEADER_LEN: usize = 8;
pub const PAYLOAD_LEN: usize = REPORT_LEN - HEADER_LEN;
pub const KEY_BYTES: usize = 3 * 126;
pub const EDGE_BYTES: usize = 3 * 46;
/// `MOUNTAIN_KEYBOARD_BRIGHTNESS_MAX`; freeRGB scales brightness in the colours.
pub const BRIGHTNESS: u8 = 100;

/// Keys that exist on ISO boards only. OpenRGB has no name for these two slots;
/// they are inferred from the column order of the wire indices (13 falls between
/// Left Shift and Z, 111 between the quote key and Enter). Not confirmed.
pub const ISO_KEYS: &[Entry] = &[("Key: \\ (ISO)", 13, 2, 5), ("Key: # (ISO)", 111, 15, 4)];

pub type Report = [u8; REPORT_LEN];

pub fn led_count() -> usize {
    KEYS.len() + ISO_KEYS.len() + EDGES.len()
}

/// All LEDs in frame order: keys, ISO-only keys, edge lights.
pub fn leds() -> impl Iterator<Item = &'static Entry> {
    KEYS.iter().chain(ISO_KEYS).chain(EDGES)
}

/// `SelectMode(CUSTOM)`: per-key colours instead of an onboard effect.
pub fn select_custom() -> Report {
    let mut r = [0; REPORT_LEN];
    r[1..7].copy_from_slice(&[0x14, 0x00, 0, 0, 0x01, 0x06]);
    r
}

/// Asks for the keyboard's state. Not in OpenRGB: documented for the Everest Max
/// by everest-mac (MIT), `docs/PROTOCOL.md`. Changes nothing.
pub fn state() -> Report {
    let mut r = [0; REPORT_LEN];
    r[1..3].copy_from_slice(&STATE_HEAD);
    r
}
pub const STATE_HEAD: [u8; 2] = [0x11, 0x00];
/// Place of the lighting mode in the answer, and the mode of [`select_custom`].
pub const MODE_AT: usize = 11;
pub const CUSTOM_MODE: u8 = 6;

/// `SendColorStartPacketCmd`.
pub fn start() -> Report {
    let mut r = [0xFF; REPORT_LEN];
    r[0..5].copy_from_slice(&[0x00, 0x14, 0x2C, 0x0A, 0x00]);
    r[6] = BRIGHTNESS;
    r
}

/// `SendColorPacketFinishCmd`, sent for steps 0, 1 and 2.
pub fn finish(step: u8) -> Report {
    let mut r = [0; REPORT_LEN];
    r[1..4].copy_from_slice(&[0x14, 0xA0, step]);
    r
}

/// `SendColorPacketCmd`.
pub fn keys(packet: usize, data: &[u8]) -> Report {
    let mut r = [0; REPORT_LEN];
    r[1..7].copy_from_slice(&[0x14, 0x2C, 0x00, 0x01, packet as u8, BRIGHTNESS]);
    r[HEADER_LEN..HEADER_LEN + data.len()].copy_from_slice(data);
    r
}

/// `SendColorEdgePacketCmd`.
pub fn edges(packet: usize, data: &[u8]) -> Report {
    let mut r = [0; REPORT_LEN];
    r[1..7].copy_from_slice(&[0x14, 0x2D, 0x0A, 0x00, packet as u8, 0xFF]);
    r[HEADER_LEN..HEADER_LEN + data.len()].copy_from_slice(data);
    r
}

fn place(entries: impl Iterator<Item = &'static Entry>, colors: &[Rgb], out: &mut [u8]) {
    for (entry, c) in entries.zip(colors) {
        out[3 * entry.1..3 * entry.1 + 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
}

/// Colours in wire order for the key and the edge packets.
pub fn buffers(colors: &[Rgb]) -> ([u8; KEY_BYTES], [u8; EDGE_BYTES]) {
    let (mut key_data, mut edge_data) = ([0; KEY_BYTES], [0; EDGE_BYTES]);
    let split = KEYS.len() + ISO_KEYS.len();
    place(KEYS.iter().chain(ISO_KEYS), &colors[..split], &mut key_data);
    place(EDGES.iter(), &colors[split..], &mut edge_data);
    (key_data, edge_data)
}
