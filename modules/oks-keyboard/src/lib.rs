// SPDX-License-Identifier: GPL-2.0-or-later
// OKS optical keyboard, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "oks-keyboard";
pub const KIND: &str = "keyboard";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[Detector {
    name: "OKS Optical Axis RGB",
    vid: 0x1c4f,
    pid: 0xee88,
    interface: Some(1),
    usage_page: None,
    usage: None,
}];

pub fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && d.interface.is_none_or(|v| v == i.interface)
            && d.usage_page.is_none_or(|v| v == i.usage_page)
            && d.usage.is_none_or(|v| v == i.usage)
    })
}

fn protocol(text: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, text)
}

#[derive(Default)]
pub struct OksKeyboard {}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Keyboard,
        layout: LedLayout {
            width: width.max(1) as u16,
            height: count.div_ceil(width.max(1)).max(1) as u16,
            leds: (0..count)
                .map(|n| Led {
                    name: format!("LED {}", n + 1),
                    pos: ((n % width.max(1)) as u16, (n / width.max(1)) as u16),
                })
                .collect(),
        },
        firmware: None,
        restore: Restore::LastFrame,
        zones: zones
            .iter()
            .map(|(name, leds)| Zone {
                name: (*name).into(),
                leds: *leds,
            })
            .collect(),
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|d| d.name.into()),
        kind: d.map(|_| DeviceKind::Keyboard),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
const COLUMNS: usize = 21;

/// Report ID 4, then head 0x5C, length, command, checksum and data.
fn report(command: u8, data: &[u8]) -> [u8; 65] {
    let mut r = [0u8; 65];
    let len = data.len() as u8;
    let checksum = [0x5c, len, command, data[data.len() - 1]]
        .iter()
        .fold(0x35u8, |a, b| a.wrapping_add(*b));
    r[..5].copy_from_slice(&[0x04, 0x5c, len, command, checksum]);
    r[5..5 + data.len()].copy_from_slice(data);
    r
}

/// Brightness, mode 0 (direct), speed 2, direction 1.
fn mode_report(brightness: u8) -> [u8; 65] {
    report(0x15, &[brightness, 0, 0, 0, 0, 2, 1, 0xff, 0xff])
}

/// Fourteen (index, R, G, B) entries and two 0xFF bytes.
fn led_report(first: usize, colors: &[Rgb]) -> [u8; 65] {
    let mut data = Vec::with_capacity(58);
    for (n, c) in colors.iter().enumerate() {
        data.extend([(first + n) as u8, c.r, c.g, c.b]);
    }
    data.extend([0xff, 0xff]);
    report(0x17, &data)
}

impl Module for OksKeyboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: MODULE_ID.into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        // Direct mode: initialise, then brightness 2 as upstream's Direct entry.
        for brightness in [0, 2] {
            hid.write(&mode_report(brightness))?;
            hid.delay_ms(2)?;
        }
        Ok(capabilities(d.name, COLUMNS, &[("Keyboard", 6 * COLUMNS)]))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if colors.len() != 6 * COLUMNS {
            return Err(protocol("wrong number of colours"));
        }
        for (n, chunk) in colors.chunks(14).enumerate() {
            hid.write(&led_report(n * 14, chunk))?;
        }
        hid.delay_ms(5)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
