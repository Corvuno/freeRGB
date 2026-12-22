// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX QuadCast S and DuoCast: two LEDs (top and bottom), direct colour only.
//! Keepalive, register save and the effect modes are not ported.
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "hyperx-microphone";

#[derive(Default)]
pub struct HyperXMicrophone {
    active: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for HyperXMicrophone {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HyperXMicrophoneController".into(),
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
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "HyperX QuadCast S".into()),
            kind: DeviceKind::Accessory,
            layout: LedLayout {
                width: 1,
                height: 2,
                leds: vec![
                    Led {
                        name: "Top".into(),
                        pos: (0, 0),
                    },
                    Led {
                        name: "Bottom".into(),
                        pos: (0, 1),
                    },
                ],
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != 2 {
            return Err(err("invalid HyperX microphone frame"));
        }
        h.send_feature(&report::direct(colors[0], colors[1]))
            .map_err(err)?;
        // Upstream waits 15 ms after each report before the next one.
        std::thread::sleep(std::time::Duration::from_millis(15));
        h.send_feature(&report::apply()).map_err(err)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
