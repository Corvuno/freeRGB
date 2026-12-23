// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX Alloy Elite 2 (and HP variant): direct per-key colour, 128 keys.
//! Brightness and the keepalive thread are not ported.
pub mod devices_table;
pub mod matrix_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "hyperx-alloy-elite-2";

#[derive(Default)]
pub struct HyperXAlloyElite2 {
    active: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for HyperXAlloyElite2 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HyperXAlloyElite2Controller".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        self.active = true;
        let mut leds: Vec<Led> = (0..report::LED_COUNT)
            .map(|n| Led {
                name: format!("Key {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect();
        let cells = report::cells();
        for (idx, x, y) in &cells {
            leds[*idx].pos = (*x, *y);
        }
        let width = cells.iter().map(|c| c.1).max().unwrap_or(0) + 1;
        let height = cells.iter().map(|c| c.2).max().unwrap_or(0) + 1;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "HyperX Alloy Elite 2".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width,
                height,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != report::LED_COUNT {
            return Err(err("invalid HyperX Alloy Elite 2 frame"));
        }
        h.send_feature(&report::init()).map_err(err)?;
        for p in report::frame(colors) {
            h.send_feature(&p).map_err(err)?;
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
