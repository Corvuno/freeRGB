// SPDX-License-Identifier: GPL-2.0-or-later
//! HyperX Alloy Origins Core (ANSI): per-key direct colour, 89 LEDs.
//! Brightness, the ABNT2 overlay and the keepalive thread are not ported.
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "hyperx-alloy-origins-core";
pub const LED_COUNT: usize = devices_table::KEY_VALUES.len();
/// upstream: `HYPERX_ALLOY_ORIGINS_CORE_ABNT2`, the regional overlay is not ported.
const VARIANT_ABNT2: u8 = 0x10;

#[derive(Default)]
pub struct HyperXAlloyOriginsCore {
    active: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for HyperXAlloyOriginsCore {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "HyperXAlloyOriginsCoreController".into(),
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
        h.write(&report::variant_request()).map_err(err)?;
        let reply = h.read(65, 1000).map_err(err)?;
        let variant = reply.get(56).copied().unwrap_or(0);
        if variant == VARIANT_ABNT2 {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "HyperX Alloy Origins Core ABNT2 layout is not ported",
            ));
        }
        self.active = true;
        let leds: Vec<Led> = (0..LED_COUNT)
            .map(|n| Led {
                name: format!("Key {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect();
        Ok(Capabilities {
            name: id
                .model
                .unwrap_or_else(|| "HyperX Alloy Origins Core".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: LED_COUNT as u16,
                height: 1,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != LED_COUNT {
            return Err(err("invalid HyperX Alloy Origins Core frame"));
        }
        let buf = report::color_buffer(colors);
        for p in report::chunks(&buf) {
            h.write(&p).map_err(err)?;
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
