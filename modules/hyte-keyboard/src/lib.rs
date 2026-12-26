// SPDX-License-Identifier: GPL-2.0-or-later
//! HYTE Keeb TKL direct colour, ported from OpenRGB `HYTEKeyboardController`
//! at bbc77470a7cba56af60989e54ba910d5ac66a3ac.
pub mod layout;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "hyte-keyboard";
pub const VID: u16 = 0x3402;
pub const PID: u16 = 0x0300;
pub const USAGE_PAGE: u16 = 0xFF11;
pub const USAGE: u16 = 0xF0;
pub const UNDERGLOW: usize = 63;

pub fn device_list() -> serde_json::Value {
    serde_json::json!([{"name":"HYTE Keeb TKL","vid":VID,"pid":PID,"kind":"keyboard","interface":null,"usage_page":USAGE_PAGE}])
}

/// The feature report that announces a stream; `zone` is 0xF0 or 0xF1.
pub fn stream_start(zone: u8) -> [u8; 9] {
    [0x00, 0x04, zone, 0, 0, 0, 0, 0, 0]
}

/// `pages` reports of 64 colour bytes each, running R, G, B across pages.
/// Upstream reads past its colour array on the last page; those slots are
/// sent as black here.
pub fn pages(colors: &[Rgb], pages: usize) -> Vec<[u8; 65]> {
    let mut bytes = colors.iter().flat_map(|c| [c.r, c.g, c.b]);
    (0..pages)
        .map(|_| {
            let mut p = [0u8; 65];
            for slot in &mut p[1..] {
                *slot = bytes.next().unwrap_or(0);
            }
            p
        })
        .collect()
}

#[derive(Default)]
pub struct Device {
    active: bool,
}

impl Module for Device {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HYTEKeyboardController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let supported =
            i.vid == VID && i.pid == PID && i.usage_page == USAGE_PAGE && i.usage == USAGE;
        Identification {
            supported,
            model: supported.then(|| "HYTE Keeb TKL".into()),
            kind: supported.then_some(DeviceKind::Keyboard),
            reason: (!supported).then(|| "not the HYTE Keeb TKL lighting interface".into()),
        }
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = self.identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        self.active = true;
        let mut leds: Vec<Led> = layout::KEYS
            .iter()
            .map(|&(_, x, y, name)| Led {
                name: name.into(),
                pos: (x.into(), y.into()),
            })
            .collect();
        // The underglow is wrapped below the keys, at the keyboard's width.
        let width = u16::from(layout::WIDTH);
        leds.extend((0..UNDERGLOW).map(|n| Led {
            name: format!("Underglow {}", n + 1),
            pos: (
                n as u16 % width,
                u16::from(layout::HEIGHT) + n as u16 / width,
            ),
        }));
        let height = u16::from(layout::HEIGHT) + (UNDERGLOW as u16).div_ceil(width);
        Ok(Capabilities {
            name: "HYTE Keeb TKL".into(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width,
                height,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![
                Zone {
                    name: "Keyboard".into(),
                    leds: layout::KEYS.len(),
                },
                Zone {
                    name: "Underglow".into(),
                    leds: UNDERGLOW,
                },
            ],
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != layout::KEYS.len() + UNDERGLOW {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "invalid HYTE keyboard frame",
            ));
        }
        let (keys, underglow) = colors.split_at(layout::KEYS.len());
        let mut slots = [Rgb::default(); 127];
        for (&(value, ..), &color) in layout::KEYS.iter().zip(keys) {
            slots[usize::from(value)] = color;
        }
        hid.send_feature(&stream_start(0xF0))?;
        for page in pages(&slots, 6) {
            hid.write(&page)?;
        }
        hid.send_feature(&stream_start(0xF1))?;
        for page in pages(underglow, 3) {
            hid.write(&page)?;
        }
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
