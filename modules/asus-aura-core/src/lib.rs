// SPDX-License-Identifier: GPL-2.0-or-later
//! ASUS Aura Core: laptop keyboards with four zones, and the ROG Strix laptops
//! with single key colours that OpenRGB has key tables for. Simulated only.
pub mod devices_table;
pub mod laptops;
pub mod report;
pub mod table;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    PlatformIdentity, Restore, Zone, MODULE_API,
};
use laptops::{Laptop, LAPTOPS};
use table::Family;

pub const MODULE_ID: &str = "asus-aura-core";
const ZONES: usize = 4;

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// The colours already sent.
    Zones(Option<[Rgb; ZONES]>),
    Laptop(&'static Laptop),
}

#[derive(Default)]
pub struct AsusAuraCore {
    state: State,
}

fn err(message: impl Into<String>) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn laptop(board: &str, hid: &mut dyn Hid) -> Result<&'static Laptop, ModuleError> {
    hid.send_feature(&report::layout_request())?;
    // Upstream takes ANSI for any answer but ISO, and for none.
    let reply = hid
        .get_feature(&[report::REPORT_ID], report::LAPTOP_REPORT)
        .unwrap_or_default();
    let iso = reply.get(12) == Some(&2);
    LAPTOPS
        .iter()
        .find(|l| l.board == board && l.iso == iso)
        .ok_or_else(|| err("no key table for this laptop"))
}

impl Module for AsusAuraCore {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AsusAuraCoreController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i, None)
    }
    fn identify_with_platform(
        &self,
        i: &InterfaceInfo,
        platform: Option<&PlatformIdentity>,
    ) -> Identification {
        table::identify(i, platform)
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_platform(i, None, None, hid)
    }
    fn initialize_with_platform(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[Zone]>,
        platform: Option<&PlatformIdentity>,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.state = State::Idle;
        let known = PlatformIdentity::default();
        let id = table::identify(i, Some(platform.unwrap_or(&known)));
        let family = table::family(i, platform).ok_or_else(|| {
            ModuleError::new(ErrorCode::Unsupported, id.reason.unwrap_or_default())
        })?;
        let (layout, zones) = match family {
            Family::Zones => {
                // `IdentifyDevice`: a keyboard answers this report.
                let answer = hid.get_feature(&[report::REPORT_ID], report::LAPTOP_REPORT)?;
                if answer.is_empty() {
                    return Err(err("the keyboard did not answer"));
                }
                self.state = State::Zones(None);
                let leds = (0..ZONES)
                    .map(|n| Led {
                        name: format!("Keyboard {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect();
                let layout = LedLayout {
                    width: ZONES as u16,
                    height: 1,
                    leds,
                };
                let zone = Zone {
                    name: "Keyboard".into(),
                    leds: ZONES,
                };
                (layout, vec![zone])
            }
            Family::Laptop(board) => {
                let laptop = laptop(board, hid)?;
                hid.send_feature(&report::full_brightness())?;
                hid.send_feature(&report::start_direct())?;
                self.state = State::Laptop(laptop);
                let leds = laptop
                    .keys
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect();
                let layout = LedLayout {
                    width: laptop.width,
                    height: laptop.height,
                    leds,
                };
                let zones = laptop
                    .zones
                    .iter()
                    .map(|&(name, leds)| Zone {
                        name: name.into(),
                        leds,
                    })
                    .collect();
                (layout, zones)
            }
        };
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "ASUS Aura Core".into()),
            kind: DeviceKind::Laptop,
            layout,
            firmware: None,
            restore: Restore::LastFrame,
            zones,
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match &mut self.state {
            State::Idle => Err(err("ASUS Aura Core module is not initialized")),
            State::Zones(sent) => {
                let colors: [Rgb; ZONES] = colors
                    .try_into()
                    .map_err(|_| err("invalid Aura Core frame length"))?;
                if *sent == Some(colors) {
                    return Ok(());
                }
                for (n, &c) in colors.iter().enumerate() {
                    hid.send_feature(&report::zone(n as u8, c))?;
                }
                hid.send_feature(&report::set())?;
                *sent = Some(colors);
                Ok(())
            }
            State::Laptop(laptop) => {
                if colors.len() != laptop.keys.len() {
                    return Err(err("invalid Aura Core frame length"));
                }
                for packet in report::direct(laptop, colors) {
                    hid.send_feature(&packet)?;
                }
                Ok(())
            }
        }
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.state = State::Idle;
        Ok(())
    }
}
#[cfg(test)]
mod tests;
