// SPDX-License-Identifier: GPL-2.0-or-later
// MSI keyboard lighting, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, colour only, no save command is sent; upstream
// notes that the device may store settings itself.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "msi-keyboard";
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
        name: "MSI Keyboard MS_1565",
        vid: 0x1462,
        pid: 0x1601,
        interface: None,
        usage_page: Some(0x00ff),
        usage: Some(0x01),
    },
    Detector {
        name: "MSI Mystic Light MS_1562",
        vid: 0x1462,
        pid: 0x1562,
        interface: None,
        usage_page: Some(0x00ff),
        usage: Some(0x01),
    },
    Detector {
        name: "MSI Mystic Light MS_1563",
        vid: 0x1462,
        pid: 0x1563,
        interface: None,
        usage_page: Some(0x00ff),
        usage: Some(0x01),
    },
    Detector {
        name: "MSI Mystic Light MS_1564",
        vid: 0x1462,
        pid: 0x1564,
        interface: None,
        usage_page: Some(0x00ff),
        usage: Some(0x01),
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
pub struct MsiKeyboard {
    /// Colours of the last frame that was sent completely.
    last: Vec<Rgb>,
    zones: usize,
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
/// MS_156x: static mode, full brightness, one colour.
fn single(c: Rgb) -> [u8; 64] {
    let mut r = [0u8; 64];
    r[..9].copy_from_slice(&[0x02, 0x00, 1, 0, 10, 1, c.r, c.g, c.b]);
    r
}

/// MS_1565: static mode with the colour in key frames 0 and 100.
fn zone_static(c: Rgb) -> [u8; 64] {
    let mut r = [0u8; 64];
    r[..10].copy_from_slice(&[0x02, 0x02, 1, 0xb0, 0x04, 0, 0, 0x0f, 0x01, 0]);
    r[10..18].copy_from_slice(&[0, c.r, c.g, c.b, 100, c.r, c.g, c.b]);
    r
}

impl Module for MsiKeyboard {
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
        self.zones = if d.pid == 0x1601 { 4 } else { 1 };
        Ok(capabilities(
            d.name,
            self.zones,
            &[("Keyboard", self.zones)],
        ))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.zones == 0 || colors.len() != self.zones {
            return Err(protocol("wrong number of colours"));
        }
        // The keyboard may store what it receives, so an unchanged frame is not sent again.
        if colors == self.last {
            return Ok(());
        }
        if self.zones == 1 {
            hid.send_feature(&single(colors[0]))?;
            self.last = colors.to_vec();
            return Ok(());
        }
        for (n, color) in colors.iter().enumerate() {
            let mut select = [0u8; 64];
            select[..3].copy_from_slice(&[0x02, 0x01, 1 << n]);
            hid.send_feature(&select)?;
            hid.send_feature(&zone_static(*color))?;
        }
        self.last = colors.to_vec();
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
