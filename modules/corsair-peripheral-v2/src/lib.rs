// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair peripheral V2 module.
//!
//! Supports eight wired mice through the hardware-controller transport
//! (see `session.rs`, `protocol.rs`), ported from OpenRGB
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac. Everything is simulated only.
//! Keyboards, headsets, wireless receivers and the software-mode controllers
//! are not claimed.
pub mod devices_table;
pub mod protocol;
pub mod session;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore, Zone,
    MODULE_API,
};

pub const MODULE_ID: &str = "corsair-peripheral-v2";

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// The mouse the module opened, with the write command and light endpoint it uses.
#[derive(Debug, Clone, Copy)]
struct Active {
    spec: &'static session::MouseSpec,
    write_cmd: u8,
    light_ctrl: u8,
}

#[derive(Default)]
pub struct CorsairPeripheralV2 {
    active: Option<Active>,
}

impl freergb_module_api::sdk::Module for CorsairPeripheralV2 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CorsairPeripheralV2Controller".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        let spec = session::open(h)?;
        let write_cmd = protocol::WRITE_WIRED_ID;
        let light_ctrl = session::probe_light_ctrl(h, write_cmd)?;
        session::enter_software_mode(h, write_cmd)?;
        self.active = Some(Active {
            spec,
            write_cmd,
            light_ctrl,
        });

        let leds = (0..spec.leds)
            .map(|n| Led {
                name: format!("LED {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| spec.name.into()),
            kind: freergb_module_api::DeviceKind::Mouse,
            layout: LedLayout {
                width: spec.leds as u16,
                height: 1,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Mouse".into(),
                leds: spec.leds,
            }],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let a = self
            .active
            .ok_or_else(|| err("Corsair V2 module is not initialized"))?;
        let rgb: Vec<[u8; 3]> = colors.iter().map(|c| [c.r, c.g, c.b]).collect();
        session::frame(h, a.spec, a.write_cmd, a.light_ctrl, &rgb)
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
