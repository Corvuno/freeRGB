// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX Fury Ultra, Pulsefire Mat and Pulsefire RGB Mouse Pad XL mousemats
//! in Direct mode.
//!
//! Ported from OpenRGB `HyperXMousematController.cpp` and
//! `RGBController_HyperXMousemat.cpp` at the pinned commit. Each frame sends the
//! three upstream feature reports. Upstream reads 32 colour slots even for the
//! 2-LED Pulsefire XL; the extra slots are sent as black here, and only the
//! device's own LEDs are taken from the frame.
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore,
    MODULE_API,
};

pub const MODULE_ID: &str = "hyperx-mousemat";

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct A {
    leds: usize,
    active: bool,
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HyperXMousematController".into(),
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
        let d = table::find(i).ok_or_else(|| err("this HyperX mousemat is not supported"))?;
        self.leds = d.leds;
        self.active = true;
        let leds: Vec<Led> = (0..d.leds)
            .map(|n| {
                let (name, pos) = if n < 15 || d.leds == 2 {
                    (format!("Underglow LED {}", n + 1), (n as u16, 0))
                } else {
                    (format!("LED Strip LED {}", n - 14), ((n - 15) as u16, 1))
                };
                Led { name, pos }
            })
            .collect();
        Ok(Capabilities {
            name: d.name.into(),
            kind: freergb_module_api::DeviceKind::Mousemat,
            layout: LedLayout {
                width: 15,
                height: 2,
                leds,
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
            return Err(err("invalid HyperX mousemat frame"));
        }
        for r in report::frame(c) {
            h.send_feature(&r).map_err(err)?;
        }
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
