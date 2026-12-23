// SPDX-License-Identifier: GPL-2.0-or-later
//! Lian Li inventory module.
//!
//! The nine USB-HID detector rows (Uni Hub SL/AL, SL/AL V2, SL V2 v0.5, SL
//! Infinity, Strimer L Connect, GA II Trinity, GA II Trinity Performance) are
//! inventoried with interface/usage-page qualifications. The generic
//! REGISTER_DETECTOR rows (Uni Hub legacy, Universal Screen, AL10) are non-HID
//! USB transports and blocked under freeRGB policy. Each HID row dispatches to
//! its own controller; nothing is claimed as supported.
//!
//! Licensing note: the upstream LianLiUniHubSL sources carry
//! GPL-2.0-only SPDX headers; porting those paths would constrain the module
//! license accordingly.
pub mod devices_table;
pub mod strimer;
pub mod table;
pub mod trinity;
pub mod unihub;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, MODULE_API,
};
pub const MODULE_ID: &str = "lianli";
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
#[derive(Default)]
pub struct LianLi {
    trinity: bool,
    /// The Uni Hub and its LED count per channel.
    hub: Option<(unihub::Hub, Vec<usize>)>,
    /// Set for the Strimer L Connect, with the time of the last frame sent.
    strimer: Option<Option<std::time::Instant>>,
}
impl freergb_module_api::sdk::Module for LianLi {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LianLiController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        zones: Option<&[freergb_module_api::Zone]>,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(err(
                "the Lian Li protocol path is not ported; this device is unsupported",
            ));
        }
        self.trinity = false;
        self.hub = None;
        self.strimer = None;
        if strimer::matches(i) {
            self.strimer = Some(None);
            return Ok(strimer_capabilities(
                id.model
                    .unwrap_or_else(|| "Lian Li Strimer L Connect".into()),
            ));
        }
        if let Some(hub) = unihub::Hub::of(i) {
            let name = id.model.unwrap_or_else(|| "Lian Li Uni Hub".into());
            let (caps, counts) = hub_capabilities(hub, name, zones)?;
            self.hub = Some((hub, counts));
            return Ok(caps);
        }
        // Upstream GetControllerInfo: one firmware request, then two reads.
        hid.write(&trinity::firmware_query())?;
        let _ = hid.read(64, -1);
        let _ = hid.read(64, -1);
        self.trinity = true;
        Ok(freergb_module_api::Capabilities {
            name: id.model.unwrap_or_else(|| "Lian Li GA II Trinity".into()),
            kind: freergb_module_api::DeviceKind::LightingController,
            layout: freergb_core::LedLayout {
                width: 2,
                height: 1,
                leds: vec![
                    freergb_core::Led {
                        name: "Inner Ring LEDs".into(),
                        pos: (0, 0),
                    },
                    freergb_core::Led {
                        name: "Outer Ring LEDs".into(),
                        pos: (1, 0),
                    },
                ],
            },
            firmware: None,
            restore: freergb_module_api::Restore::LastFrame,
            zones: vec![freergb_module_api::Zone {
                name: "Ring".into(),
                leds: 2,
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
    fn frame(
        &mut self,
        colors: &[freergb_core::Rgb],
        hid: &mut dyn Hid,
    ) -> Result<(), ModuleError> {
        if let Some(last) = &mut self.strimer {
            if colors.len() != strimer::STRIPS.iter().sum::<usize>() {
                return Err(err("invalid Strimer frame length"));
            }
            if last.is_some_and(|t| t.elapsed().as_millis() < strimer::INTERVAL_MS) {
                return Ok(());
            }
            for p in strimer::frame(colors) {
                hid.write(&p)?;
            }
            *last = Some(std::time::Instant::now());
            return Ok(());
        }
        if let Some((hub, counts)) = &self.hub {
            if colors.len() != counts.iter().sum::<usize>() {
                return Err(err("invalid Uni Hub frame length"));
            }
            return unihub::send(*hub, counts, colors, hid);
        }
        if !self.trinity {
            return Err(err("Lian Li module is not initialized"));
        }
        let [inner, outer] = colors else {
            return Err(err("GA II Trinity needs two colours: inner and outer ring"));
        };
        hid.write(&trinity::static_colour(
            (inner.r, inner.g, inner.b),
            (outer.r, outer.g, outer.b),
        ))?;
        Ok(())
    }
    fn shutdown(
        &mut self,
        _: Option<freergb_core::Rgb>,
        _: &mut dyn Hid,
    ) -> Result<(), ModuleError> {
        Ok(())
    }
}
fn strimer_capabilities(name: String) -> Capabilities {
    let zones: Vec<_> = strimer::STRIPS
        .iter()
        .enumerate()
        .map(|(n, &leds)| freergb_module_api::Zone {
            name: if n < 6 {
                format!("24 Pin ATX Strip {n}")
            } else {
                format!("8 Pin GPU Strip {}", n - 6)
            },
            leds,
        })
        .collect();
    let leds = zones
        .iter()
        .enumerate()
        .flat_map(|(row, zone)| {
            (0..zone.leds).map(move |n| freergb_core::Led {
                name: format!("{} LED {n}", zone.name),
                pos: (n as u16, row as u16),
            })
        })
        .collect();
    Capabilities {
        name,
        kind: freergb_module_api::DeviceKind::LightingController,
        layout: freergb_core::LedLayout {
            width: 27,
            height: 12,
            leds,
        },
        firmware: None,
        restore: freergb_module_api::Restore::LastFrame,
        zones,
    }
}
/// One zone per channel. Without a configuration every channel has four fans.
fn hub_capabilities(
    hub: unihub::Hub,
    name: String,
    zones: Option<&[freergb_module_api::Zone]>,
) -> Result<(Capabilities, Vec<usize>), ModuleError> {
    let per_fan = hub.leds_per_fan();
    let zones: Vec<freergb_module_api::Zone> = match zones {
        Some(z) if !z.is_empty() => {
            if z.len() > hub.channels()
                || z.iter()
                    .any(|z| z.leds % per_fan != 0 || z.leds > per_fan * hub.max_fans())
            {
                return Err(err("Uni Hub zones must be whole fans on existing channels"));
            }
            z.to_vec()
        }
        _ => (1..=hub.channels())
            .map(|n| freergb_module_api::Zone {
                name: format!("Channel {n}"),
                leds: per_fan * 4,
            })
            .collect(),
    };
    let counts: Vec<usize> = zones.iter().map(|z| z.leds).collect();
    let width = counts.iter().copied().max().unwrap_or(0);
    if width == 0 {
        return Err(err("Uni Hub has no LEDs configured"));
    }
    let leds = zones
        .iter()
        .enumerate()
        .flat_map(|(row, zone)| {
            (0..zone.leds).map(move |n| freergb_core::Led {
                name: format!("{}, LED {}", zone.name, n + 1),
                pos: (n as u16, row as u16),
            })
        })
        .collect();
    let capabilities = Capabilities {
        name,
        kind: freergb_module_api::DeviceKind::LightingController,
        layout: freergb_core::LedLayout {
            width: width as u16,
            height: counts.len() as u16,
            leds,
        },
        firmware: None,
        restore: freergb_module_api::Restore::LastFrame,
        zones,
    };
    Ok((capabilities, counts))
}
#[cfg(test)]
mod tests;
