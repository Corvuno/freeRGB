// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod ite;
pub mod k500_matrix;
pub mod report;
pub mod table;
pub mod zones;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
pub const MODULE_ID: &str = "lenovo";
#[derive(Default)]
pub struct Lenovo {
    protocol: &'static str,
    leds: usize,
    pid: u16,
    profile: u8,
    tables: Vec<&'static zones::Table>,
    active: bool,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
impl Module for Lenovo {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LenovoControllers".into(),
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
        let d = table::device(i).ok_or_else(|| err("unsupported Lenovo device"))?;
        if !table::identify(i).supported {
            return Err(err(
                "Lenovo protocol path for this device is not fully ported (audit)",
            ));
        }
        self.protocol = d.protocol;
        self.pid = d.pid;
        self.active = false;
        self.tables.clear();
        if self.protocol == "legacy" {
            h.send_feature(&ite::legacy_mode(0xb2))?;
            self.tables = ite::legacy_zones(d.pid, h)?;
        } else if self.protocol == "gen7-8" {
            self.profile = ite::gen7_profile(d.pid, h)?;
            h.send_feature(&ite::gen7_direct(d.pid, 1, self.profile))?;
            self.tables = ite::gen7_zones(d.pid);
        }
        let (width, height, leds, zones) = if self.tables.is_empty() {
            let leds: Vec<_> = (0..d.leds)
                .map(|n| Led {
                    name: format!("LED {n}"),
                    pos: (n as u16, 0),
                })
                .collect();
            (d.leds as u16, 1, leds, vec![])
        } else {
            keyboard_layout(&self.tables)
        };
        self.leds = leds.len();
        self.active = true;
        Ok(Capabilities {
            name: table::identify(i).model.unwrap_or_else(|| "Lenovo".into()),
            kind: if self.tables.is_empty() {
                DeviceKind::Accessory
            } else {
                DeviceKind::Keyboard
            },
            layout: LedLayout {
                width,
                height,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones,
        })
    }
    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || c.len() != self.leds {
            return Err(err("invalid Lenovo frame"));
        }
        match self.protocol {
            "legacy" => {
                for p in ite::legacy_packets(&self.tables, c) {
                    h.send_feature(&p)?;
                }
            }
            "gen7-8" => {
                // Gen 10 may ignore colours unless direct mode is set again.
                if matches!(self.pid, 0xc195 | 0xc197) {
                    h.send_feature(&ite::gen7_direct(self.pid, 1, self.profile))?;
                }
                h.send_feature(&ite::gen7_frame(self.pid, &self.tables, c))?;
            }
            "four-zone" => {
                h.send_feature(&report::four_zone(c)).map_err(err)?;
            }
            "m300" => {
                h.write(&report::m300(c[0])).map_err(err)?;
            }
            "k500" => {
                for p in report::k500(c) {
                    h.write(&p).map_err(err)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if std::mem::take(&mut self.active) {
            // Hand the lighting back to the keyboard.
            match self.protocol {
                "legacy" => {
                    h.send_feature(&ite::legacy_mode(0xb1))?;
                }
                "gen7-8" => {
                    h.send_feature(&ite::gen7_direct(self.pid, 2, self.profile))?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
/// Stacks the zones of a keyboard into one matrix.
fn keyboard_layout(tables: &[&zones::Table]) -> (u16, u16, Vec<Led>, Vec<Zone>) {
    let mut leds = Vec::new();
    let mut zones = Vec::new();
    let (mut width, mut height) = (0, 0);
    for t in tables {
        leds.extend(t.leds.iter().map(|&(_, x, y, name)| Led {
            name: name.into(),
            pos: (x.into(), height + u16::from(y)),
        }));
        zones.push(Zone {
            name: t.name.into(),
            leds: t.leds.len(),
        });
        width = width.max(t.width);
        height += t.height;
    }
    (width, height, leds, zones)
}
#[cfg(test)]
mod tests;
