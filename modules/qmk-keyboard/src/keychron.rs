// SPDX-License-Identifier: GPL-2.0-or-later
//! Keychron's protocol, ported from OpenRGB's `QMKKeychronController`,
//! Copyright (C) 2026 Amadej Kastelic and Adam Honse. The mode is only set in
//! RAM; the save command does not exist in this port.
use crate::tables::PATCHES;
use crate::{ask, colors_per_report, try_ask, Key, Keys, Order};
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::ModuleError;

const GET_KEYCODE: u8 = 0x04;
const SET_VALUE: u8 = 0x07;
const GET_FIRMWARE: u8 = 0xA1;
const GET_FEATURES: u8 = 0xA2;
const RGB: u8 = 0xA8;

const RGB_VERSION: u8 = 0x01;
const RGB_LED_COUNT: u8 = 0x05;
const RGB_LED_INDEX: u8 = 0x06;
const RGB_SET_TYPE: u8 = 0x08;
const RGB_SET_COLOR: u8 = 0x0A;

const FEATURE_RGB: u16 = 1 << 7;
const ROWS: u8 = 32;
/// `KEYCHRON_QHE_PER_KEY_RGB_EFFECT`.
const EFFECT_PER_KEY: u8 = 0x17;

pub fn open(patch: usize, hid: &mut dyn Hid) -> Result<Keys, ModuleError> {
    let firmware = try_ask(hid, &[GET_FIRMWARE], 1)?.map(|reply| {
        let text = reply[1..].split(|b| *b == 0).next().unwrap_or_default();
        String::from_utf8_lossy(text).into_owned()
    });
    // The two firmware families differ by one byte in this answer.
    let features = try_ask(hid, &[GET_FEATURES], 1)?.map_or(0, |r| {
        if r[1] == 0 {
            u16::from_le_bytes([r[2], r[3]])
        } else {
            u16::from_le_bytes([r[1], r[2]])
        }
    });
    let version = try_ask(hid, &[RGB, RGB_VERSION], 2)?;
    let version = version.map_or(0, |r| u16::from_be_bytes([r[2], r[3]]));
    if features & FEATURE_RGB == 0 && version == 0 {
        return Err(crate::unsupported(
            "the firmware has no lighting control; a newer Keychron firmware may add it",
        ));
    }
    let reply = ask(hid, &[RGB, RGB_LED_COUNT], 2)?;
    let count = u16::from_be_bytes([reply[2], reply[3]]);
    crate::check_count(count)?;

    let mut keys: Vec<Option<Key>> = vec![None; count.into()];
    for row in 0..ROWS {
        // A keyboard refuses rows that it does not have.
        let Some(reply) = try_ask(hid, &[RGB, RGB_LED_INDEX, row, 0xFF, 0xFF, 0xFF], 2)? else {
            continue;
        };
        for (col, led) in reply[3..].iter().enumerate() {
            // 0xFF is "no light" even on a keyboard with 256.
            if *led != 0xFF {
                if let Some(key @ None) = keys.get_mut(usize::from(*led)) {
                    *key = Some(Key {
                        row,
                        col: col as u8,
                        code: 0,
                    });
                }
            }
        }
    }
    if keys.len() <= crate::MAX_NAMED_LEDS {
        for key in keys.iter_mut().flatten() {
            if let Some(reply) = try_ask(hid, &[GET_KEYCODE, 0, key.row, key.col], 1)? {
                key.code = u16::from_be_bytes([reply[4], reply[5]]);
            }
        }
    }
    place(&mut keys, PATCHES[patch]);
    Ok(Keys {
        keys,
        firmware: firmware.filter(|f| !f.is_empty()),
    })
}

/// Moves keys from their wiring position to where they are on the keyboard.
/// Each entry looks at the original positions, as moves can form chains.
fn place(keys: &mut [Option<Key>], patch: &[[u8; 4]]) {
    let wired = keys.to_vec();
    for &[from_row, from_col, row, col] in patch {
        let led = wired
            .iter()
            .position(|k| k.is_some_and(|k| (k.row, k.col) == (from_row, from_col)));
        if let Some(key) = led.and_then(|led| keys[led].as_mut()) {
            (key.row, key.col) = (row, col);
        }
    }
}

pub fn direct(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    // RGB matrix channel, effect.
    ask(hid, &[SET_VALUE, 0x03, 0x02, EFFECT_PER_KEY], 1)?;
    ask(hid, &[RGB, RGB_SET_TYPE, 0], 2)?;
    Ok(())
}

pub fn show(colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    colors_per_report(colors, &[RGB, RGB_SET_COLOR], Order::Byte, hid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chained_moves_start_from_the_wiring_position() {
        let key = |col| {
            Some(Key {
                row: 0,
                col,
                code: 0,
            })
        };
        let mut keys = [key(1), key(2), None];
        place(&mut keys, &[[0, 1, 0, 2], [0, 2, 0, 3]]);
        assert_eq!(keys, [key(2), key(3), None]);
    }
}
