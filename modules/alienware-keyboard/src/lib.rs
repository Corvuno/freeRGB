// SPDX-License-Identifier: GPL-2.0-or-later
//! Alienware AW410K and AW510K in per-key direct colour.
//!
//! Ported from OpenRGB `AlienwareAW410KController` / `AW510K` at the pinned
//! commit. Known difference: upstream pads the key list with `size % 4` empty
//! keys and then always reads four per report, so it reads past the end of the
//! list. Here the unused places of the last report are empty keys (all zero).
//! The report announcing the key count carries the real count, as upstream.
pub mod keys;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore,
    MODULE_API,
};

fn err(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn keyboard(keys: &[keys::Key]) -> Vec<Led> {
    keys.iter()
        .map(|&(_, x, y, name)| Led {
            name: name.into(),
            pos: (x.into(), y.into()),
        })
        .collect()
}

pub const MODULE_ID: &str = "alienware-keyboard";

#[derive(Default)]
pub struct A {
    keys: &'static [keys::Key],
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AlienwareKeyboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d = table::find(i).ok_or_else(|| err("this device is not supported"))?;
        let (table, width, height) = if d.pid == 0x1968 {
            (keys::AW410K, keys::AW410K_WIDTH, keys::AW410K_HEIGHT)
        } else {
            (keys::AW510K, keys::AW510K_WIDTH, keys::AW510K_HEIGHT)
        };
        self.keys = table;
        let _ = hid;
        Ok(Capabilities {
            name: d.name.into(),
            kind: table::kind(d.pid),
            layout: LedLayout {
                width,
                height,
                leds: keyboard(table),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.keys.is_empty() || colors.len() != self.keys.len() {
            return Err(err("invalid Alienware frame"));
        }
        // `DeviceUpdateLEDs`, with upstream's pauses.
        hid.write(&report::initialize())?;
        hid.delay_ms(2)?;
        hid.send_feature(&report::feature(0x05, 0x01, 0x51, 0x00))?;
        hid.delay_ms(10)?;
        hid.write(&report::commit())?;
        hid.delay_ms(20)?;
        hid.send_feature(&report::feature(0x0e, self.keys.len() as u8, 0x00, 0x01))?;
        hid.delay_ms(10)?;
        for packet in report::colours(self.keys, colors) {
            hid.write(&packet)?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // Upstream restores nothing on exit.
        *self = A::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
