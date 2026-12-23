// SPDX-License-Identifier: GPL-2.0-or-later
//! Legacy Wooting keyboards (VID 03EB, usage page 0x1337): direct per-key colour, V1 protocol.
//! One init feature report (command 33) and 50 ms at start, as upstream SendInitialize().
//! Each frame is five 129-byte writes with a CRC16 trailer. Keepalive is not ported.
pub mod devices_table;
pub mod led_index_table;
pub mod matrix_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "wooting-v1";

#[derive(Default)]
pub struct WootingV1 {
    slots: Vec<usize>,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for WootingV1 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "WootingKeyboardController V1".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        let (cells, width, height) =
            report::cells(i.pid).ok_or_else(|| err("no Wooting V1 layout for this PID"))?;
        // upstream WootingV1KeyboardController constructor -> SendInitialize(): one 8-byte
        // feature report with command 33 (WOOTING_COLOR_INIT_COMMAND), then 50 ms.
        h.send_feature(&report::init_feature())?;
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.slots = cells.iter().map(|c| c.0).collect();
        let leds: Vec<Led> = cells
            .iter()
            .enumerate()
            .map(|(n, c)| Led {
                name: format!("Key {}", n + 1),
                pos: (c.1, c.2),
            })
            .collect();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Wooting".into()),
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
        if self.slots.is_empty() || colors.len() != self.slots.len() {
            return Err(err("invalid Wooting V1 frame"));
        }
        for r in report::frame(colors, &self.slots) {
            h.write(&r).map_err(err)?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.slots.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
