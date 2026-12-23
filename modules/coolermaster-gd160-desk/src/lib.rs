// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master GD160 ARGB Gaming Desk (upstream `CMGD160Controller`, direct colour only).
//! The first frame turns on software control. Each frame sends 14 direct packets: front side, then back side.
//! Neither `ResetDevice` nor a mode or custom-colour write is sent. See PROVENANCE.md.
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore,
    MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-gd160-desk";

#[derive(Default)]
pub struct CoolerMasterGd160 {
    software: bool,
    ready: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

fn write_all(h: &mut dyn Hid, packets: &[[u8; report::PACKET]]) -> Result<(), ModuleError> {
    for p in packets {
        h.write(p).map_err(err)?;
    }
    Ok(())
}

impl Module for CoolerMasterGd160 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMGD160Controller".into(),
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
        // upstream's constructor calls ResetDevice(); that is not ported (see PROVENANCE.md)
        self.ready = true;
        let mut leds = Vec::with_capacity(2 * report::PER_SIDE);
        for side in ["Front", "Back"] {
            let row = u16::from(side == "Back");
            for k in 0..report::PER_SIDE {
                leds.push(Led {
                    name: format!("{side} LED {}", k + 1),
                    pos: (k as u16, row),
                });
            }
        }
        Ok(Capabilities {
            name,
            kind: freergb_module_api::DeviceKind::Other,
            layout: LedLayout {
                width: report::PER_SIDE as u16,
                height: 2,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != 2 * report::PER_SIDE {
            return Err(err("invalid desk frame"));
        }
        // upstream SendColorData: software control first, if it is not on yet
        if !self.software {
            write_all(h, &report::control(true))?;
            self.software = true;
        }
        write_all(h, &report::frame(colors))
    }

    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        // Hand control back to the hardware, as upstream does with SetControlMode(false).
        if self.software {
            write_all(h, &report::control(false))?;
            self.software = false;
        }
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
