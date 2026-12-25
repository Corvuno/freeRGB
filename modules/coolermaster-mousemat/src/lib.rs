// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master MP750 mousepads: direct colour and mode (upstream `CMMP750Controller`).
//! The constructor reads the status once. Each frame sends the full state (mode row, colour, speed)
//! as one write. No save packet is sent.
pub mod report;
pub mod table;
pub mod tables;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-mousemat";

#[derive(Default)]
pub struct CoolerMasterMousemat {
    mode: u8,
    speed: usize,
    colour: Rgb,
    ready: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for CoolerMasterMousemat {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMP750Controller".into(),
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
        // upstream GetStatus; on failure upstream uses Colour Cycle, white and normal speed
        h.write(&report::status_request()).map_err(err)?;
        let status = h
            .read(report::PACKET, report::TIMEOUT_MS)
            .ok()
            .and_then(|r| report::parse_status(&r));
        match status {
            Some(s) if (s.mode as usize) < tables::COLOUR_MODE_DATA.len() => {
                self.mode = s.mode;
                self.colour = s.colour;
                self.speed = s.speed;
            }
            _ => {
                self.mode = report::MODE_COLOR_CYCLE;
                self.colour = Rgb {
                    r: 0xFF,
                    g: 0xFF,
                    b: 0xFF,
                };
                self.speed = report::SPEED_NORMAL;
            }
        }
        self.ready = true;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Cooler Master MP750".into()),
            kind: DeviceKind::Mousemat,
            layout: LedLayout {
                width: 1,
                height: 1,
                leds: vec![Led {
                    name: "Mousepad".into(),
                    pos: (0, 0),
                }],
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != 1 {
            return Err(err("invalid MP750 frame"));
        }
        // upstream SetColor -> SendUpdate: the colour is kept as state and the whole state is written
        self.colour = colors[0];
        // the mode read at start may be Off or a random-colour mode, which drops the colour
        self.mode = report::MODE_STATIC;
        h.write(&report::update(self.mode, self.speed, self.colour))
            .map_err(err)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
