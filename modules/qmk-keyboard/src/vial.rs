// SPDX-License-Identifier: GPL-2.0-or-later
//! VialRGB, ported from OpenRGB's `QMKVialRGBController`, Copyright (C) 2025
//! Adam Honse. The mode is only set in RAM; the save command does not exist
//! in this port.
use crate::{ask, colors_per_report, Key, Keys, Order};
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::ModuleError;

const GET_PROTOCOL_VERSION: u8 = 0x01;
const GET_KEYCODE: u8 = 0x04;
const SET_VALUE: u8 = 0x07;
const GET_VALUE: u8 = 0x08;
const VIAL_COMMAND: u8 = 0xFE;

const SET_MODE: u8 = 0x41;
const DIRECT_FASTSET: u8 = 0x42;
const GET_SUPPORTED: u8 = 0x42;
const GET_NUMBER_LEDS: u8 = 0x43;
const GET_LED_INFO: u8 = 0x44;

const EFFECT_DIRECT: u16 = 1;
const EFFECT_END: u16 = 0xFFFF;

fn unsupported(message: &str) -> ModuleError {
    crate::unsupported(message)
}

fn effects(hid: &mut dyn Hid) -> Result<Vec<u16>, ModuleError> {
    let mut found = Vec::new();
    let mut last = 0u16;
    loop {
        let [lo, hi] = last.to_le_bytes();
        let reply = ask(hid, &[GET_VALUE, GET_SUPPORTED, lo, hi], 2)?;
        for pair in reply[2..32].chunks(2) {
            let effect = u16::from_le_bytes([pair[0], pair[1]]);
            if effect == EFFECT_END {
                return Ok(found);
            }
            // The list ascends; anything else would never end.
            if effect <= last {
                return Err(crate::error("invalid effect list"));
            }
            found.push(effect);
            last = effect;
        }
    }
}

pub fn open(hid: &mut dyn Hid) -> Result<Keys, ModuleError> {
    let via = ask(hid, &[GET_PROTOCOL_VERSION], 1)?;
    if u16::from_le_bytes([via[2], via[3]]) < 9 {
        return Err(unsupported("the firmware has no Vial support"));
    }
    // This one answer does not repeat the command.
    let vial = ask(hid, &[VIAL_COMMAND], 0)?;
    let version = u32::from_le_bytes([vial[0], vial[1], vial[2], vial[3]]);
    if version < 4 || vial[12] & 1 == 0 {
        return Err(unsupported("the firmware has no VialRGB support"));
    }
    if !effects(hid)?.contains(&EFFECT_DIRECT) {
        return Err(unsupported("the firmware has no direct colour mode"));
    }
    let reply = ask(hid, &[GET_VALUE, GET_NUMBER_LEDS], 2)?;
    let count = u16::from_le_bytes([reply[2], reply[3]]);
    crate::check_count(count)?;
    let with_names = usize::from(count) <= crate::MAX_NAMED_LEDS / 2;
    let mut keys = Vec::new();
    for led in 0..count {
        let [lo, hi] = led.to_le_bytes();
        let info = ask(hid, &[GET_VALUE, GET_LED_INFO, lo, hi], 2)?;
        let (row, col) = (info[5], info[6]);
        if row == 0xFF || col == 0xFF {
            keys.push(None);
            continue;
        }
        let mut code = 0;
        if with_names {
            let key = ask(hid, &[GET_KEYCODE, 0, row, col], 1)?;
            code = u16::from_be_bytes([key[4], key[5]]);
        }
        keys.push(Some(Key { row, col, code }));
    }
    Ok(Keys {
        keys,
        firmware: None,
    })
}

pub fn direct(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let [lo, hi] = EFFECT_DIRECT.to_le_bytes();
    ask(hid, &[SET_VALUE, SET_MODE, lo, hi], 0)?;
    Ok(())
}

pub fn show(colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    colors_per_report(colors, &[SET_VALUE, DIRECT_FASTSET], Order::Word, hid)
}
