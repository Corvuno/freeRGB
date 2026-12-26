// SPDX-License-Identifier: GPL-2.0-or-later
//! ASUS Aura USB: the addressable header controllers, ROG/TUF keyboards and
//! the smaller devices in [`extra`].
//! The other detector rows are listed but not driven.
pub mod devices_table;
pub mod extra;
pub mod report;
pub mod scope_tkl;
pub mod table;
pub mod tuf;
pub mod tuf_layouts;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use table::Family;
pub const MODULE_ID: &str = "asus-aura-usb";
/// `AURA_ADDRESSABLE_MAX_LEDS`
pub const MAX_HEADER_LEDS: usize = 500;
/// Upstream starts headers empty; freeRGB lights this many until configured.
pub const DEFAULT_HEADER_LEDS: usize = 120;
/// More headers than any known board; a larger answer is not trusted.
const MAX_HEADERS: usize = 8;

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// LED count per addressable header.
    Headers(Vec<usize>),
    ScopeTkl,
    Tuf {
        layout: &'static tuf_layouts::Layout,
        per_key: bool,
        claymore: bool,
    },
    /// Controller and LED count.
    Extra(extra::Extra, usize),
}

#[derive(Default)]
pub struct AsusAuraUsb {
    state: State,
}

fn err(message: impl Into<String>) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

/// LED count per header, the zones and the firmware string.
type Headers = (Vec<usize>, Vec<Zone>, Option<String>);

fn headers(hid: &mut dyn Hid, zones: Option<&[Zone]>) -> Result<Headers, ModuleError> {
    hid.write(&report::request(report::FIRMWARE_REQUEST))?;
    let firmware = hid.read(65, 100)?;
    let firmware = (firmware.get(1) == Some(&0x02)).then(|| {
        firmware
            .iter()
            .skip(2)
            .take(16)
            .take_while(|b| b.is_ascii_graphic())
            .map(|&b| char::from(b))
            .collect()
    });
    hid.write(&report::request(report::CONFIG_REQUEST))?;
    let reply = hid.read(65, 100)?;
    if reply.get(1) != Some(&0x30) {
        return Err(err("no ASUS Aura configuration table"));
    }
    // config table = reply[4..]; byte 0x02 is the addressable header count.
    let count = usize::from(reply.get(6).copied().unwrap_or(0));
    if count == 0 || count > MAX_HEADERS {
        return Err(err(format!("unsupported ASUS Aura header count {count}")));
    }
    let zones: Vec<Zone> = match zones {
        Some(z) if !z.is_empty() => {
            if z.len() > count || z.iter().any(|z| z.leds > MAX_HEADER_LEDS) {
                return Err(err("ASUS Aura zones exceed the headers or their length"));
            }
            z.to_vec()
        }
        _ => (1..=count)
            .map(|n| Zone {
                name: format!("Addressable RGB Header {n}"),
                leds: DEFAULT_HEADER_LEDS,
            })
            .collect(),
    };
    Ok((zones.iter().map(|z| z.leds).collect(), zones, firmware))
}

impl Module for AsusAuraUsb {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AsusAuraUSBController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        zones: Option<&[Zone]>,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.state = State::Idle;
        let id = table::identify(i);
        let family = table::family(i).ok_or_else(|| {
            ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.clone().unwrap_or_default(),
            )
        })?;
        let name = id.model.unwrap_or_else(|| "ASUS Aura USB".into());
        let (kind, width, height, leds, zones, firmware) = match family {
            Family::Addressable => {
                let (counts, zones, firmware) = headers(hid, zones)?;
                let total: usize = counts.iter().sum();
                if total == 0 || total > freergb_module_api::MAX_LEDS {
                    return Err(err("ASUS Aura frame must have 1 to 4096 LEDs"));
                }
                // Upstream selects direct mode per non-empty header before colours.
                for (channel, &count) in counts.iter().enumerate() {
                    if count > 0 {
                        hid.write(&report::addressable_direct_mode(channel as u8))?;
                    }
                }
                let width = counts.iter().copied().max().unwrap_or(0);
                let leds = zones
                    .iter()
                    .enumerate()
                    .flat_map(|(row, zone)| {
                        (0..zone.leds).map(move |n| Led {
                            name: format!("{}, LED {}", zone.name, n + 1),
                            pos: (n as u16, row as u16),
                        })
                    })
                    .collect::<Vec<_>>();
                let rows = counts.len();
                self.state = State::Headers(counts);
                (
                    DeviceKind::LightingController,
                    width,
                    rows,
                    leds,
                    zones,
                    firmware,
                )
            }
            Family::ScopeTkl => {
                let leds = scope_tkl::LEDS
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect();
                let zones = [("Keyboard", 86), ("Logo", 2), ("Underglow", 26)]
                    .map(|(name, leds)| Zone {
                        name: name.into(),
                        leds,
                    })
                    .to_vec();
                self.state = State::ScopeTkl;
                (DeviceKind::Keyboard, 18, 9, leds, zones, None)
            }
            Family::Extra(x) => {
                let count = extra::start(x, hid)?;
                let mut names = x.leds();
                if names.is_empty() {
                    names = (1..=count).map(|n| format!("LED {n}")).collect();
                }
                let leds: Vec<_> = names
                    .into_iter()
                    .enumerate()
                    .map(|(n, name)| Led {
                        name,
                        pos: (n as u16, 0),
                    })
                    .collect();
                let zones = vec![Zone {
                    name: "Lighting".into(),
                    leds: count,
                }];
                self.state = State::Extra(x, count);
                (x.kind(), count, 1, leds, zones, None)
            }
            Family::Tuf | Family::Claymore => {
                let claymore = family == Family::Claymore;
                let (layout, per_key) = if claymore {
                    let layout = tuf::claymore_layout(hid)?;
                    tuf::claymore_take_control(hid)?;
                    (layout, true)
                } else {
                    let (layouts, per_key) =
                        tuf::model(i).ok_or_else(|| err("unknown keyboard"))?;
                    (tuf::layout(layouts, hid)?, per_key)
                };
                let leds: Vec<_> = layout
                    .keys
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect();
                let zones = vec![Zone {
                    name: "Keyboard".into(),
                    leds: leds.len(),
                }];
                self.state = State::Tuf {
                    layout,
                    per_key,
                    claymore,
                };
                (
                    DeviceKind::Keyboard,
                    layout.width.into(),
                    layout.height.into(),
                    leds,
                    zones,
                    None,
                )
            }
        };
        Ok(Capabilities {
            name,
            kind,
            layout: LedLayout {
                width: width as u16,
                height: height as u16,
                leds,
            },
            firmware,
            restore: Restore::LastFrame,
            zones,
        })
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match &self.state {
            State::Idle => Err(err("ASUS Aura module is not initialized")),
            State::Headers(counts) => {
                if colors.len() != counts.iter().sum::<usize>() {
                    return Err(err("invalid Aura frame length"));
                }
                let mut rest = colors;
                for (channel, &count) in counts.iter().enumerate() {
                    let (header, tail) = rest.split_at(count);
                    rest = tail;
                    for packet in report::direct_packets(channel as u8, header) {
                        hid.write(&packet)?;
                    }
                }
                Ok(())
            }
            State::ScopeTkl => {
                if colors.len() != scope_tkl::LEDS.len() {
                    return Err(err("invalid Aura frame length"));
                }
                for packet in report::keyboard_packets(colors) {
                    hid.write(&packet)?;
                }
                // Upstream reads one report "to apply"; a timeout is not an error.
                let _ = hid.read(65, 100);
                Ok(())
            }
            State::Extra(x, count) => {
                if colors.len() != *count {
                    return Err(err("invalid Aura frame length"));
                }
                extra::frame(*x, colors, hid)
            }
            State::Tuf {
                layout, per_key, ..
            } => {
                if colors.len() != layout.keys.len() {
                    return Err(err("invalid Aura frame length"));
                }
                for packet in tuf::packets(layout, *per_key, colors) {
                    hid.write(&packet)?;
                    // Upstream waits up to 20 ms for the answer to each packet.
                    let _ = hid.read(65, 20);
                }
                Ok(())
            }
        }
    }
    fn shutdown(&mut self, _: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match std::mem::take(&mut self.state) {
            State::Tuf { claymore: true, .. } => tuf::claymore_release(hid),
            _ => Ok(()),
        }
    }
}
#[cfg(test)]
mod tests;
