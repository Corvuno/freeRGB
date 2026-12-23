// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX Alloy Origins 60 and 65 (and HP variants): direct per-key colour.
//! 60 has 71 colour slots, 65 has 77. Keepalive and brightness are not ported.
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

pub const MODULE_ID: &str = "hyperx-alloy-origins-60-65";

#[derive(Default)]
pub struct HyperXAlloyOrigins60and65 {
    led_count: usize,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for HyperXAlloyOrigins60and65 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HyperXAlloyOrigins60and65Controller".into(),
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
        let layout = report::layout(i.pid).ok_or_else(|| err("no layout for this product"))?;
        self.led_count = layout.led_count;
        let mut leds: Vec<Led> = (0..layout.led_count)
            .map(|n| Led {
                name: format!("Key {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect();
        for (idx, x, y) in &layout.cells {
            leds[*idx].pos = (*x, *y);
        }
        let width = layout.cells.iter().map(|c| c.1).max().unwrap_or(0) + 1;
        let height = layout.cells.iter().map(|c| c.2).max().unwrap_or(0) + 1;
        Ok(Capabilities {
            name: id
                .model
                .unwrap_or_else(|| "HyperX Alloy Origins 60/65".into()),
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
        if self.led_count == 0 || colors.len() != self.led_count {
            return Err(err("invalid HyperX Alloy Origins 60/65 frame"));
        }
        h.send_feature(&report::init()).map_err(err)?;
        for p in report::frame(colors) {
            h.send_feature(&p).map_err(err)?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.led_count = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
