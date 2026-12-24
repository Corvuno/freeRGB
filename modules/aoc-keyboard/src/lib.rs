// SPDX-License-Identifier: GPL-2.0-or-later
//! AOC GK500 in per-key direct colour.
//!
//! Ported from OpenRGB `AOCKeyboardController` at the pinned commit: start
//! report, one 361-byte feature report with 120 colour slots per channel, end
//! report. Key values and positions come from upstream's
//! `KeyboardLayoutManager`. Known difference: slots without a key are zero
//! here (upstream leaves them uninitialised).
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

pub const MODULE_ID: &str = "aoc-keyboard";

#[derive(Default)]
pub struct A {
    active: bool,
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AOCKeyboardController".into(),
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
        self.active = true;
        let _ = hid;
        Ok(Capabilities {
            name: d.name.into(),
            kind: table::kind(d.pid),
            layout: LedLayout {
                width: keys::GK500_WIDTH,
                height: keys::GK500_HEIGHT,
                leds: keyboard(keys::GK500),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != keys::GK500.len() {
            return Err(err("invalid AOC frame"));
        }
        hid.write(&report::marker(report::START))?;
        hid.delay_ms(5)?;
        hid.send_feature(&report::colours(colors))?;
        hid.delay_ms(5)?;
        hid.write(&report::marker(report::END))?;
        hid.delay_ms(5)?;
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
