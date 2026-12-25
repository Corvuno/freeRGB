// SPDX-License-Identifier: GPL-2.0-or-later
//! Logitech G633, G635, G733 and G935 lighting through HID++ 2.0 feature 0x8070
//! (Color LED Effects), ported from OpenRGB commit
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac. Modified for freeRGB: brokered HID,
//! static colours only, nothing is saved to the device.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "logitech-headset";
pub const VID: u16 = 0x046d;
/// upstream: LogitechControllerDetect.cpp
pub const DEVICES: &[(u16, &str)] = &[
    (0x0a5c, "Logitech G633 Gaming Headset"),
    (0x0a89, "Logitech G635 Gaming Headset"),
    (0x0ab5, "Logitech G733 Gaming Headset"),
    (0x0afe, "Logitech G733 Gaming Headset"),
    (0x0b1f, "Logitech G733 Gaming Headset"),
    (0x0a87, "Logitech G935 Gaming Headset"),
];

/// Feature page of Color LED Effects.
const COLOR_LED_EFFECTS: u16 = 0x8070;
/// Effect id of the fixed colour.
const STATIC: u16 = 0x0001;
// Function numbers, in the high nibble.
const GET_INFO: u8 = 0x00;
const GET_ZONE_INFO: u8 = 0x10;
const GET_EFFECT_INFO: u8 = 0x20;
const SET_EFFECT: u8 = 0x30;
const SET_SW_CONTROL: u8 = 0x80;
/// upstream: HIDPP20_SW_ID
const SW_ID: u8 = 0x07;
const MAX_ZONES: u8 = 8;
const MAX_EFFECTS: u8 = 32;

/// A long HID++ report to the headset itself (device index 0xFF).
pub fn request(feature: u8, function: u8, data: &[u8]) -> [u8; 20] {
    let mut p = [0; 20];
    p[..4].copy_from_slice(&[0x11, 0xff, feature, function | SW_ID]);
    p[4..4 + data.len()].copy_from_slice(data);
    p
}

/// upstream: SetZoneEffect with effect 0x0001 and `persist = false`.
pub fn set_static(feature: u8, zone: u8, effect: u8, c: Rgb) -> [u8; 20] {
    let mut data = [0; 16];
    data[..5].copy_from_slice(&[zone, effect, c.r, c.g, c.b]);
    if c.r != 0 || c.g != 0 || c.b != 0 {
        data[5] = 0x02;
    }
    // data[12] stays 0: the colour is not saved.
    request(feature, SET_EFFECT, &data)
}

fn error(code: ErrorCode, text: &str) -> ModuleError {
    ModuleError::new(code, text)
}

/// Sends a request and returns the 16 data bytes of the matching answer,
/// skipping unrelated reports such as volume or battery events.
fn call(h: &mut dyn Hid, packet: [u8; 20]) -> Result<[u8; 16], ModuleError> {
    h.write(&packet)?;
    for _ in 0..8 {
        let answer = h.read(20, 300)?;
        if answer.is_empty() {
            break;
        }
        if answer.len() < 6 || answer[..2] != packet[..2] {
            continue;
        }
        // HID++ 2.0 error report: 0xFF, then the failed feature and function.
        if answer[2] == 0xff && answer[3..5] == packet[2..4] {
            return Err(error(ErrorCode::Protocol, "the headset rejected a request"));
        }
        if answer[2..4] == packet[2..4] {
            let mut data = [0; 16];
            let n = (answer.len() - 4).min(16);
            data[..n].copy_from_slice(&answer[4..4 + n]);
            return Ok(data);
        }
    }
    Err(error(ErrorCode::Timeout, "the headset did not answer"))
}

#[derive(Default)]
pub struct Headset {
    feature: u8,
    /// (zone index, index of its static effect), in frame order.
    zones: Vec<(u8, u8)>,
}

/// Index of the feature and every lighting zone that offers a fixed colour.
fn discover(h: &mut dyn Hid) -> Result<(u8, Vec<(u8, u8)>), ModuleError> {
    let page = COLOR_LED_EFFECTS.to_be_bytes();
    let feature = call(h, request(0, GET_INFO, &page))?[0];
    if feature == 0 {
        return Err(error(
            ErrorCode::Unsupported,
            "the headset has no Color LED Effects feature",
        ));
    }
    let count = call(h, request(feature, GET_INFO, &[]))?[0].min(MAX_ZONES);
    let mut zones = Vec::new();
    for zone in 0..count {
        let effects = call(h, request(feature, GET_ZONE_INFO, &[zone, 0]))?[3].min(MAX_EFFECTS);
        for effect in 0..effects {
            let info = call(h, request(feature, GET_EFFECT_INFO, &[zone, effect, 0, 0]))?;
            if u16::from_be_bytes([info[2], info[3]]) == STATIC {
                zones.push((zone, effect));
                break;
            }
        }
    }
    if zones.is_empty() {
        return Err(error(
            ErrorCode::Unsupported,
            "the headset reports no lighting zone",
        ));
    }
    Ok((feature, zones))
}

fn name(i: &InterfaceInfo) -> Option<&'static str> {
    DEVICES
        .iter()
        .find(|(pid, _)| i.vid == VID && i.pid == *pid)
        .map(|(_, name)| *name)
}

impl Module for Headset {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        // upstream: REGISTER_HID_DETECTOR_IPU(.., 3, 0xFF43, 514)
        let lighting = i.interface == 3 && i.usage_page == 0xff43 && i.usage == 0x0202;
        let model = name(i);
        let supported = lighting && model.is_some();
        Identification {
            supported,
            model: model.map(Into::into),
            kind: model.map(|_| DeviceKind::Headset),
            reason: (!supported)
                .then(|| "not the lighting interface of a supported Logitech headset".to_string()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = self.identify(i);
        if !id.supported {
            return Err(error(ErrorCode::Unsupported, "unsupported headset"));
        }
        let (feature, zones) = discover(h)?;
        // Take over the lighting; shutdown hands it back to the headset.
        call(h, request(feature, SET_SW_CONTROL, &[1, 1]))?;
        let leds = zones.len();
        (self.feature, self.zones) = (feature, zones);
        Ok(Capabilities {
            name: id.model.unwrap_or_default(),
            kind: DeviceKind::Headset,
            layout: LedLayout {
                width: leds as u16,
                height: 1,
                leds: (0..leds)
                    .map(|n| Led {
                        name: format!("Zone {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Headset".into(),
                leds,
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.zones.is_empty() || colors.len() != self.zones.len() {
            return Err(error(ErrorCode::Protocol, "invalid headset frame"));
        }
        for (&(zone, effect), &color) in self.zones.iter().zip(colors) {
            call(h, set_static(self.feature, zone, effect, color))?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !std::mem::take(&mut self.zones).is_empty() {
            call(h, request(self.feature, SET_SW_CONTROL, &[0, 0]))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
