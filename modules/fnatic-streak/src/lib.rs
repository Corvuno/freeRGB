// SPDX-License-Identifier: GPL-2.0-or-later
//! Fnatic Streak and miniStreak (full and mini) in per-key direct mode.
//!
//! Ported from OpenRGB `FnaticStreakController.cpp` and
//! `RGBController_FnaticStreak.cpp` at the pinned commit: colour frames use the
//! fragmented `0F 03` request, and a `07` keepalive is sent when no frame has
//! arrived for a tick. Streak65 takes one colour for the whole
//! keyboard.
pub mod devices_table;
pub mod layout;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "fnatic-streak";

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct A {
    leds: usize,
    active: bool,
    frame_seen: bool,
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "FnaticStreakController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[freergb_module_api::Zone]>,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(err("this Fnatic Streak variant is not supported"));
        }
        // upstream GetLEDCount: miniStreak 106, Streak 124; LED value = index.
        if id.model.as_deref() == Some("Fnatic Streak65") {
            self.leds = 1;
            self.active = true;
            self.frame_seen = false;
            return Ok(Capabilities {
                name: "Fnatic Streak65".into(),
                kind: DeviceKind::Keyboard,
                layout: LedLayout {
                    width: 1,
                    height: 1,
                    leds: vec![Led {
                        name: "Keyboard".into(),
                        pos: (0, 0),
                    }],
                },
                firmware: None,
                restore: Restore::LastFrame,
                zones: vec![],
            });
        }
        let mini = id.model.as_deref() == Some("Fnatic miniStreak");
        self.leds = if mini { 106 } else { 124 };
        self.active = true;
        self.frame_seen = false;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Fnatic Streak".into()),
            kind: DeviceKind::Keyboard,
            layout: {
                let (width, pos): (u16, &[(u16, u16)]) = if self.leds == 106 {
                    (layout::MINI_WIDTH, &layout::MINI)
                } else {
                    (layout::FULL_WIDTH, &layout::FULL)
                };
                LedLayout {
                    width,
                    height: layout::HEIGHT,
                    leds: (0..self.leds)
                        .map(|n| Led {
                            name: format!("Key {n}"),
                            pos: pos[n],
                        })
                        .collect(),
                }
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn tick_interval_ms(&self) -> Option<u64> {
        Some(500)
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream KeepaliveThread: send 07 when no update for more than 500 ms.
        if self.active && !self.frame_seen {
            for p in report::keepalive() {
                h.write(&p).map_err(err)?;
            }
        }
        self.frame_seen = false;
        Ok(())
    }

    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || c.len() != self.leds {
            return Err(err("invalid Fnatic Streak frame"));
        }
        if self.leds == 1 {
            h.write(&report::direct_65([c[0].r, c[0].g, c[0].b]))
                .map_err(err)?;
            self.frame_seen = true;
            return Ok(());
        }
        let mut buf = Vec::with_capacity(self.leds * 3);
        for color in c {
            buf.extend_from_slice(&[color.r, color.g, color.b]);
        }
        for p in report::direct(&buf) {
            h.write(&p).map_err(err)?;
        }
        self.frame_seen = true;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream has no colour restore on exit; stop the keepalive only.
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
