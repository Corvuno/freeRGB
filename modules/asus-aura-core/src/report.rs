// SPDX-License-Identifier: GPL-2.0-or-later
//! Feature reports of both upstream controllers. Two of their commands are left
//! out on purpose: `B4` stores the colours in the keyboard, and `BD` replaces
//! the user's settings for the lights while booting and sleeping.
use crate::laptops::Laptop;
use freergb_core::Rgb;

pub const REPORT_ID: u8 = 0x5d;
const SET_ZONE: u8 = 0xb3;
const SET: u8 = 0xb5;
const BRIGHTNESS: u8 = 0xba;
const DIRECT: u8 = 0xbc;
const LAYOUT: u8 = 0x05;

pub const ZONE_REPORT: usize = 17;
pub const LAPTOP_REPORT: usize = 64;

fn report<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut p = [0; N];
    p[0] = REPORT_ID;
    p[1..=bytes.len()].copy_from_slice(bytes);
    p
}

/// `SendUpdate` with the static mode and the speed upstream sends for it.
pub fn zone(index: u8, c: Rgb) -> [u8; ZONE_REPORT] {
    report(&[SET_ZONE, index + 1, 0, c.r, c.g, c.b, 0xff, 0])
}

/// `SendSet`: show the zones sent before. Without `B4` they are not stored.
pub fn set() -> [u8; ZONE_REPORT] {
    report(&[SET])
}

/// `GetKeyboardLayout`; byte 12 of the answer is 2 for ISO.
pub fn layout_request() -> [u8; LAPTOP_REPORT] {
    report(&[LAYOUT, 0x20, 0x31, 0, 0x10])
}

/// `SendBrightness` with the highest of the four levels.
pub fn full_brightness() -> [u8; LAPTOP_REPORT] {
    report(&[BRIGHTNESS, 0xc5, 0xc4, 3])
}

/// `SendInitDirectMode`
pub fn start_direct() -> [u8; LAPTOP_REPORT] {
    report(&[DIRECT])
}

/// LEDs from this index on are sent in the last report.
const KEYS: usize = 167;
const PER_REPORT: usize = 16;
/// The last report has room for 18 more LEDs.
const SLOTS: usize = KEYS + 18;

/// `SetLedsDirect`
pub fn direct(laptop: &Laptop, colors: &[Rgb]) -> Vec<[u8; LAPTOP_REPORT]> {
    let mut slots = [Rgb::default(); SLOTS];
    // Where two LEDs share an index the later one wins, as upstream.
    for (key, &c) in laptop.keys.iter().zip(colors) {
        slots[usize::from(key.0)] = c;
    }
    let fill = |mut p: [u8; LAPTOP_REPORT], leds: &[Rgb]| {
        for (out, c) in p[9..].as_chunks_mut::<3>().0.iter_mut().zip(leds) {
            *out = [c.r, c.g, c.b];
        }
        p
    };
    let (keys, rest) = slots.split_at(KEYS);
    let mut out: Vec<_> = keys
        .chunks(PER_REPORT)
        .enumerate()
        .map(|(n, leds)| {
            let first = (n * PER_REPORT) as u8;
            let header = [DIRECT, 0, 1, 1, 1, first, leds.len() as u8, 0];
            fill(report(&header), leds)
        })
        .collect();
    out.push(fill(report(&[DIRECT, 0, 1, 4]), rest));
    out
}
