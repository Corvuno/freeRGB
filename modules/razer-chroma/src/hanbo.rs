// SPDX-License-Identifier: GPL-2.0-or-later
//! Hanbo Chroma cooler lighting (`RazerHanboController`, Copyright (C) 2025
//! Joseph East and OpenRGB contributors). Plain 65-byte output reports, Direct
//! mode only. Pump and fan speed commands do not exist in this port.
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::ModuleError;

const REPORT_LEN: usize = 65;
const READ_TIMEOUT_MS: i32 = 2;
/// LEDs of the pump cap and the three fans.
const ZONES: [usize; 4] = [16, 18, 18, 18];
pub const LEDS: usize = 70;

fn report(command: u8, arguments: &[u8]) -> [u8; REPORT_LEN] {
    let mut report = [0; REPORT_LEN];
    report[1] = command;
    report[2..2 + arguments.len()].copy_from_slice(arguments);
    report
}

/// `GetFirmware`, then `SetDirectMode`. The reply also carries the serial
/// number, which is not looked at.
pub fn setup(hid: &mut dyn Hid) -> Result<Option<String>, ModuleError> {
    hid.write(&report(0x01, &[1]))?;
    // The cooler answers twice; upstream uses the second answer.
    let mut reply = hid.read(REPORT_LEN, READ_TIMEOUT_MS)?;
    let second = hid.read(REPORT_LEN, READ_TIMEOUT_MS)?;
    if !second.is_empty() {
        reply = second;
    }
    let firmware = match reply[..] {
        [0x02, ..] if reply.len() > 30 => Some(format!(
            "{}.{}.{}",
            reply[29],
            reply[30] >> 4,
            reply[30] & 0x0F
        )),
        _ => None,
    };
    for (command, arguments) in [
        (0x82, &[1][..]),
        (0x80, &[1, 0, 1]),
        (0x80, &[1, 1, 1]),
        (0x82, &[1]),
    ] {
        hid.write(&report(command, arguments))?;
        hid.read(REPORT_LEN, READ_TIMEOUT_MS)?;
    }
    Ok(firmware)
}

/// `SetZoneLeds` for every zone: green, red, blue.
pub fn colors(colors: &[Rgb]) -> Vec<[u8; REPORT_LEN]> {
    let mut colors = colors.iter();
    ZONES
        .iter()
        .enumerate()
        .map(|(zone, &leds)| {
            let mut arguments = vec![0x01, 0x07, 0, 0, 0, 0, zone as u8];
            arguments.extend(colors.by_ref().take(leds).flat_map(|c| [c.g, c.r, c.b]));
            report(if zone == 0 { 0x32 } else { 0x40 }, &arguments)
        })
        .collect()
}
