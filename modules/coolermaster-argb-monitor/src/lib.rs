// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master GM27-FQS and GM34-CWQ ARGB monitors (upstream `CMMonitorController`, direct colour only).
//! The first frame turns on software control. Each frame sends the seven direct packets. No mode write,
//! custom-colour write or save command is sent. See PROVENANCE.md.
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-argb-monitor";

#[derive(Default)]
pub struct CoolerMasterArgbMonitor {
    software: bool,
    ready: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for CoolerMasterArgbMonitor {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMMonitorController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        _h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        let Some(name) = id.model.clone() else {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        };
        // upstream CMMonitorController has no writes in its constructor
        self.ready = true;
        let leds: Vec<Led> = (0..report::LEDS)
            .map(|k| Led {
                name: (k + 1).to_string(),
                pos: (k as u16, 0),
            })
            .collect();
        Ok(Capabilities {
            name,
            kind: DeviceKind::Other,
            layout: LedLayout {
                width: report::LEDS as u16,
                height: 1,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != report::LEDS {
            return Err(err("invalid monitor frame"));
        }
        // upstream SendDirect: software control first, if it is not on yet
        if !self.software {
            h.write(&report::control(true)).map_err(err)?;
            self.software = true;
        }
        for p in report::frame(colors) {
            h.write(&p).map_err(err)?;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        // Hand control back to the hardware, as upstream does with SetSoftwareModeEnabled(false).
        if self.software {
            h.write(&report::control(false)).map_err(err)?;
            self.software = false;
        }
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
