// SPDX-License-Identifier: GPL-2.0-or-later
//! Ducky Shine 7 / One 2 RGB and One 2 RGB TKL in per-key direct colour.
//!
//! Ported from OpenRGB `DuckyKeyboardController.cpp` and
//! `RGBController_DuckyKeyboard.cpp` at the pinned commit. Each frame sends the
//! upstream start packet, eight data packets and the terminate packet, each
//! followed by upstream's 2 ms pause. Known differences: upstream's colour buffer
//! is partly uninitialised past the device's keys (the TKL has 108 keys); here
//! those bytes are zero. Key positions are a single row, since the upstream
//! key-name matrix is not used for the display.
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "ducky-keyboard";

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct A {
    leds: usize,
    active: bool,
}

impl A {
    fn write(&mut self, report: &[u8], h: &mut dyn Hid) -> Result<(), ModuleError> {
        h.write(report).map_err(err)?;
        h.delay_ms(2).map_err(err)?;
        Ok(())
    }
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "DuckyKeyboardController".into(),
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
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d = table::find(i).ok_or_else(|| err("this Ducky keyboard is not supported"))?;
        self.leds = d.leds;
        self.active = true;
        // upstream SendInitialize, sent when the controller is created.
        self.write(&report::init(), h)?;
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
            return Err(err("invalid Ducky keyboard frame"));
        }
        // upstream DeviceUpdateLEDs: colour bytes in key order, 3 per key.
        let mut colours = [0u8; report::COLOUR_BYTES];
        for (k, color) in c.iter().enumerate() {
            colours[k * 3..k * 3 + 3].copy_from_slice(&[color.r, color.g, color.b]);
        }
        // upstream SendColors
        self.write(&report::colour_start(), h)?;
        let mut rest: &[u8] = &colours;
        for packet_id in 0..8u8 {
            let (p, used) = report::colour_data(packet_id, rest);
            self.write(&p, h)?;
            rest = &rest[used..];
        }
        self.write(&report::colour_end(), h)?;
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
