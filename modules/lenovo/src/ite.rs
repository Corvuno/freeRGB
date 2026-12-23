// SPDX-License-Identifier: GPL-2.0-or-later
//! The per-LED Legion keyboards (ITE 048d): `LenovoUSBController` (Gen 5/6 and
//! Y740) and `LenovoUSBController_Gen7_8` (Gen 7 to 10), direct colours only.
//! The profile write (07 CB) stores lighting in the keyboard and is never sent.
use crate::err;
use crate::zones::{self as z, Table};
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::ModuleError;

const LEGACY_SIZE: usize = 192;
const GEN7_SIZE: usize = 960;

/// `LEGION_7GEN10` and `LEGION_5GEN10` carry the payload length in bytes 2/3.
fn gen10(pid: u16) -> bool {
    pid == 0xc197 || pid == 0xc195
}

/// `getInformation`: ask, then fetch the feature report and take byte 4.
fn legacy_info(id: u8, hid: &mut dyn Hid) -> Result<Option<u8>, ModuleError> {
    let mut request = vec![0; LEGACY_SIZE];
    request[..2].copy_from_slice(&[0x07, id]);
    hid.send_feature(&request)?;
    Ok(hid.get_feature(&[0x07], LEGACY_SIZE)?.get(4).copied())
}

#[derive(Clone, Copy)]
enum Layout {
    Ansi,
    Iso,
    Japan,
}

/// `RGBController_LenovoUSB`: the constructor's queries and `SetupZones`.
pub fn legacy_zones(pid: u16, hid: &mut dyn Hid) -> Result<Vec<&'static Table>, ModuleError> {
    let region = |value: Option<u8>| match value {
        Some(41) => Layout::Japan,
        Some(16..=40) => Layout::Iso,
        _ => Layout::Ansi,
    };
    let code = |value: Option<u8>, iso: u8| match value {
        Some(0x97) => Layout::Japan,
        Some(v) if v == iso => Layout::Iso,
        _ => Layout::Ansi,
    };
    let keyboard = |layout| match layout {
        Layout::Ansi => &z::LEGION_Y760_KBD_ANSI,
        Layout::Iso => &z::LEGION_Y760_KBD_ISO,
        Layout::Japan => &z::LEGION_Y760_KBD_JP,
    };
    Ok(match pid {
        0xc935 => {
            let small = matches!(legacy_info(0x01, hid)?, Some(0..=100));
            let iso = matches!(legacy_info(0x04, hid)?, Some(16..=48));
            let keys = match (small, iso) {
                (true, false) => &z::LEGION_Y740_15_KBD_ANSI,
                (true, true) => &z::LEGION_Y740_15_KBD_ISO,
                (false, false) => &z::LEGION_Y740_17_KBD_ANSI,
                (false, true) => &z::LEGION_Y740_17_KBD_ISO,
            };
            vec![
                keys,
                &z::LEGION_Y740_LOGO,
                &z::LEGION_Y740_PWRBTN,
                &z::LEGION_Y740_VENTS,
                &z::LEGION_Y740_PORTS,
            ]
        }
        0xc956 => vec![
            keyboard(region(legacy_info(0x04, hid)?)),
            &z::LEGION_Y750_LOGO,
            &z::LEGION_Y750_VENTS,
            &z::LEGION_Y750_NEON,
        ],
        0xc957 => vec![keyboard(code(legacy_info(0x01, hid)?, 0x91))],
        0xc967 => vec![keyboard(code(legacy_info(0x01, hid)?, 0x8f))],
        0xc968 => vec![
            keyboard(region(legacy_info(0x07, hid)?)),
            &z::LEGION_Y760_LOGO,
            &z::LEGION_Y760_VENT_LEFT,
            &z::LEGION_Y760_VENT_RIGHT,
            &z::LEGION_Y760_VENT_BACK_RIGHT,
            &z::LEGION_Y760_VENT_BACK_LEFT,
            &z::LEGION_Y760_NEON,
        ],
        _ => return Err(err("no zone table for this Lenovo keyboard")),
    })
}

/// `setDeviceSoftwareMode` (B2) and `setDeviceHardwareMode` (B1).
pub fn legacy_mode(mode: u8) -> [u8; LEGACY_SIZE] {
    let mut packet = [0; LEGACY_SIZE];
    packet[..2].copy_from_slice(&[0x07, mode]);
    packet
}

/// `DeviceUpdateLEDs` + `setZoneLeds`: neighbouring zones with the same id
/// share packets, 47 LEDs each.
pub fn legacy_packets(tables: &[&Table], colors: &[Rgb]) -> Vec<[u8; LEGACY_SIZE]> {
    let leds: Vec<(u8, u8, Rgb)> = tables
        .iter()
        .flat_map(|t| t.leds.iter().map(|led| (t.id, led.0)))
        .zip(colors)
        .map(|((zone, led), &c)| (zone, led, c))
        .collect();
    leds.chunk_by(|a, b| a.0 == b.0)
        .flat_map(|zone| zone.chunks(47))
        .map(|chunk| {
            let mut packet = [0; LEGACY_SIZE];
            packet[..3].copy_from_slice(&[0x07, 0xa0 + chunk[0].0, chunk.len() as u8]);
            for (slot, &(_, led, c)) in packet[4..].as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
                *slot = [led, c.r, c.g, c.b];
            }
            packet
        })
        .collect()
}

/// `SetupZones` of the Gen 7+ controller.
pub fn gen7_zones(pid: u16) -> Vec<&'static Table> {
    if pid == 0xc195 {
        return vec![&z::LEGION_5GEN10_KBD_24ZONE];
    }
    let mut tables = vec![&z::LEGION7_GEN7AND8_KBD_ANSI, &z::LEGION7_GEN7AND8_NEON];
    match pid {
        0xc978 => tables.extend([&z::LEGION_7GEN7_LOGO, &z::LEGION_7GEN7_VENTS]),
        0xc197 => tables.extend([&z::LEGION_7GEN7_LOGO, &z::LEGION_7GEN10_VENTS]),
        _ => {}
    }
    tables
}

fn gen7_request(pid: u16, command: u8, length: u8, payload: &[u8]) -> [u8; GEN7_SIZE] {
    let mut packet = [0; GEN7_SIZE];
    packet[..4].copy_from_slice(&[0x07, command, 0xc0, 0x03]);
    if gen10(pid) {
        packet[2..4].copy_from_slice(&[length, 0]);
    }
    packet[4..4 + payload.len()].copy_from_slice(payload);
    packet
}

/// `getCurrentProfileId` (CA); 1 when the keyboard does not answer.
pub fn gen7_profile(pid: u16, hid: &mut dyn Hid) -> Result<u8, ModuleError> {
    hid.send_feature(&gen7_request(pid, 0xca, 1, &[]))?;
    Ok(hid
        .get_feature(&[0x07], GEN7_SIZE)?
        .get(4)
        .copied()
        .unwrap_or(1))
}

/// `setLedsDirectOn` (`on` 1) and `setLedsDirectOff` (`on` 2).
pub fn gen7_direct(pid: u16, on: u8, profile: u8) -> [u8; GEN7_SIZE] {
    gen7_request(pid, 0xd0, 2, &[on, profile])
}

/// `setLedsDirect` (A1): LED number, zone id, red, green, blue per LED.
pub fn gen7_frame(pid: u16, tables: &[&Table], colors: &[Rgb]) -> [u8; GEN7_SIZE] {
    let mut packet = [0; GEN7_SIZE];
    packet[..2].copy_from_slice(&[0x07, 0xa1]);
    let leds = tables
        .iter()
        .flat_map(|t| t.leds.iter().map(|led| (led.0, t.id)));
    let mut count = 0;
    for (slot, ((led, zone), c)) in packet[4..]
        .as_chunks_mut::<5>()
        .0
        .iter_mut()
        .zip(leds.zip(colors))
    {
        *slot = [led, zone, c.r, c.g, c.b];
        count += 1;
    }
    if gen10(pid) {
        packet[2..4].copy_from_slice(&u16::to_le_bytes(count * 5));
    } else {
        packet[2..4].copy_from_slice(&[0xc0, 0x03]);
    }
    packet
}
