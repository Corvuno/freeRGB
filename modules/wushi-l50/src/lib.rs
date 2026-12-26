// SPDX-License-Identifier: GPL-2.0-or-later
// JSAUX RGB docking station, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "wushi-l50";
pub const KIND: &str = "accessory";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[Detector {
    name: "JSAUX RGB Docking Station",
    vid: 0x306f,
    pid: 0x1234,
    interface: None,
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
pub struct WushiL50 {}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Accessory,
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
        kind: d.map(|_| DeviceKind::Accessory),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
/// Static effect (1), speed 1, brightness 2 and four zone colours. Windows
/// needs the report ID 0xCC in front, as upstream does.
fn report(colors: &[Rgb], windows: bool) -> [u8; 65] {
    let mut r = [0u8; 65];
    let at = usize::from(windows);
    if windows {
        r[0] = 0xcc;
    }
    r[at..at + 4].copy_from_slice(&[0x16, 1, 1, 2]);
    for (n, c) in colors.iter().enumerate() {
        r[at + 4 + n * 3..at + 7 + n * 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    r
}

impl Module for WushiL50 {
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
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        Ok(capabilities(d.name, 4, &[("Dock", 4)]))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if colors.len() != 4 {
            return Err(protocol("wrong number of colours"));
        }
        hid.send_feature(&report(colors, cfg!(windows)))?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
