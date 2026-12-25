// SPDX-License-Identifier: GPL-2.0-or-later
//! Cougar 700K EVO keyboard and Revenger ST mouse, direct colour only.
//!
//! Ported from OpenRGB `CougarKeyboardController` and
//! `CougarRevengerSTController` at the pinned commit. The keyboard's save and
//! profile commands are never sent.
pub mod keys;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore, Zone,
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

pub const MODULE_ID: &str = "cougar";

#[derive(Default)]
pub struct A {
    leds: usize,
    mouse: bool,
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CougarController".into(),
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
        self.mouse = d.pid == 0x0412;
        if self.mouse {
            // Upstream selects direct mode for the three zones when it opens.
            for zone in 0..3 {
                hid.send_feature(&report::mouse_direct_mode(zone))?;
            }
            self.leds = 3;
            let names = ["Bottom", "Mouse wheel", "Logo"];
            let leds = (0..3)
                .map(|n| Led {
                    name: names[n].into(),
                    pos: (n as u16, 0),
                })
                .collect();
            let zones = names
                .map(|name| Zone {
                    name: name.into(),
                    leds: 1,
                })
                .to_vec();
            return Ok(Capabilities {
                name: d.name.into(),
                kind: table::kind(d.pid),
                layout: LedLayout {
                    width: 3,
                    height: 1,
                    leds,
                },
                firmware: None,
                restore: Restore::LastFrame,
                zones,
            });
        }
        self.leds = keys::COUGAR.len();
        Ok(Capabilities {
            name: d.name.into(),
            kind: table::kind(d.pid),
            layout: LedLayout {
                width: keys::COUGAR_WIDTH,
                height: keys::COUGAR_HEIGHT,
                leds: keyboard(keys::COUGAR),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.leds == 0 || colors.len() != self.leds {
            return Err(err("invalid Cougar frame"));
        }
        if self.mouse {
            for (zone, &color) in colors.iter().enumerate() {
                for packet in report::mouse_colour(zone, color) {
                    hid.send_feature(&packet)?;
                }
            }
        } else {
            for packet in report::keyboard(colors) {
                hid.write(&packet)?;
                hid.delay_ms(1)?;
            }
        }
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
