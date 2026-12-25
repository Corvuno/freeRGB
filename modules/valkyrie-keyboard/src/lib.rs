// SPDX-License-Identifier: GPL-2.0-or-later
//! Valkyrie VK99 and VK99 Pro keyboards in per-key direct colour.
//!
//! Ported from OpenRGB `ValkyrieKeyboardController.cpp` and
//! `RGBController_ValkyrieKeyboard.cpp` at the pinned commit. Each frame sends
//! the initialise report, seven colour reports, the terminate reports and then
//! waits 33 ms, as upstream does. Known differences: positions are a single row
//! (the upstream key matrix is not used for display); upstream's 1 ms pauses are
//! kept, and the feature reads it makes are sent and their replies ignored.
pub mod devices_table;
pub mod key_codes;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "valkyrie-keyboard";

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct A {
    keys: Vec<[u8; 4]>,
    leds: usize,
    active: bool,
}

impl A {
    fn send(&mut self, r: &[u8], h: &mut dyn Hid) -> Result<(), ModuleError> {
        h.send_feature(r).map_err(err)?;
        h.delay_ms(1).map_err(err)?;
        Ok(())
    }
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "ValkyrieKeyboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[freergb_module_api::Zone]>,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d = table::find(i).ok_or_else(|| err("this Valkyrie keyboard is not supported"))?;
        // upstream: interface 3 uses key_code_99, every other interface key_code_103.
        let codes: &[u8] = if d.interface == 3 {
            &key_codes::KEY_CODES_99
        } else {
            &key_codes::KEY_CODES_103
        };
        self.keys = codes.iter().map(|c| [*c, 0, 0, 0]).collect();
        self.leds = d.leds;
        self.active = true;
        Ok(Capabilities {
            name: d.name.into(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: d.leds as u16,
                height: 1,
                leds: (0..d.leds)
                    .map(|n| Led {
                        name: format!("Key {n}"),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || c.len() != self.leds {
            return Err(err("invalid Valkyrie frame"));
        }
        // upstream SendColors: key code and colour per key, in key order.
        let mut keys = self.keys.clone();
        for (k, color) in keys.iter_mut().zip(c.iter()) {
            k[1] = color.r;
            k[2] = color.g;
            k[3] = color.b;
        }
        self.send(&report::init(), h)?;
        let _ = h.get_feature(&[0], 65);
        h.delay_ms(1).map_err(err)?;
        for i in 0..=6 {
            let p = report::colour_packet(&keys, i);
            self.send(&p, h)?;
        }
        // SendTerminateColorPacket
        self.send(&report::terminate_zero(), h)?;
        self.send(&report::terminate(), h)?;
        let _ = h.get_feature(&[0], 65);
        h.delay_ms(33).map_err(err)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream has no colour restore on exit.
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
