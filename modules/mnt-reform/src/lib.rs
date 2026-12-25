// SPDX-License-Identifier: GPL-2.0-or-later
// MNT Reform keyboards, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "mnt-reform";
pub const KIND: &str = "keyboard";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "MNT Reform Keyboard",
        vid: 0x1209,
        pid: 0x6d02,
        interface: Some(0),
        usage_page: Some(0x0001),
        usage: Some(0x06),
    },
    Detector {
        name: "MNT Pocket Reform Keyboard",
        vid: 0x1209,
        pid: 0x6d06,
        interface: Some(0),
        usage_page: Some(0x0001),
        usage: Some(0x06),
    },
];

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
pub struct MntReform {
    cols: usize,
}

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
const ROWS: usize = 6;

/// "xXRGB", the row index, then one BGR triple per column.
fn row_report(row: u8, keys: &[Rgb]) -> Vec<u8> {
    let mut report = b"xXRGB".to_vec();
    report.push(row);
    for c in keys {
        report.extend([c.b, c.g, c.r]);
    }
    report
}

impl Module for MntReform {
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
        self.cols = if d.pid == 0x6d02 { 14 } else { 12 };
        Ok(capabilities(
            d.name,
            self.cols,
            &[("Keyboard", ROWS * self.cols)],
        ))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.cols == 0 || colors.len() != ROWS * self.cols {
            return Err(protocol("wrong number of colours"));
        }
        for (row, keys) in colors.chunks(self.cols).enumerate() {
            hid.write(&row_report(row as u8, keys))?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
