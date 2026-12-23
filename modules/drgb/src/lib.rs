// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod report;
pub mod table;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MAX_LEDS, MODULE_API,
};
pub const MODULE_ID: &str = "drgb";
/// LED limit of protocol versions 1 and 3 (`RGBData[1801*3]` upstream).
pub const MAX_SERIAL_LEDS: usize = 1800;
/// Port of `DRGBController::GetChannelName`.
pub fn channel_name(channels: usize, channel: usize) -> String {
    let (label, number) = match (channels, channel) {
        (6, 0) => ("Strimer ATX", 1),
        (6, 1 | 2) => ("Channel C", channel),
        (6, 3) => ("Strimer GPU", 1),
        (6, _) => ("Channel D", channel - 3),
        (10 | 12, _) => ("Channel ", channel + 1),
        (14, 0..=3) => ("LCD ", channel + 1),
        (14, 4 | 5) => ("LED ", channel + 1),
        (14, _) => ("ARGB ", channel - 5),
        (_, 0..=7) => ("Channel A", channel + 1),
        (_, 8..=15) => ("Channel B", channel - 7),
        (30, 16..=23) => ("Channel C", channel - 15),
        (30, _) => ("Channel D", channel - 23),
        (_, 16..=21) => ("Channel C", channel - 15),
        (_, 22..=27) => ("Channel D", channel - 21),
        _ => ("Channel E", channel - 27),
    };
    format!("{label}{number}")
}
#[derive(Default)]
pub struct Drgb {
    channel_counts: Vec<usize>,
    version: u8,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
impl Module for Drgb {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "DRGBController".into(),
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
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        let dev = crate::devices_table::DEVICES
            .iter()
            .find(|d| d.pid == i.pid)
            .ok_or_else(|| err("no DeepRGB detector"))?;
        if dev.version != 1 && dev.version != 2 && dev.version != 3 && dev.version != 4 {
            return Err(err("DeepRGB version is not ported yet"));
        }
        // Upstream starts every channel empty until the user sizes it. freeRGB
        // lights them by default, shortened where the host's LED limit requires.
        // Versions 1 and 3 number their packets in one byte and upstream stops
        // at 1800 LEDs; beyond that the numbers wrap.
        let limit = if matches!(dev.version, 1 | 3) {
            MAX_SERIAL_LEDS
        } else {
            MAX_LEDS
        };
        let default_leds = dev.leds_per_channel.min(limit / dev.channels);
        let zones_out: Vec<Zone> = match zones {
            Some(z) if !z.is_empty() => {
                if z.len() > dev.channels || z.iter().any(|z| z.leds > dev.leds_per_channel) {
                    return Err(err(
                        "DeepRGB zones exceed the controller's channels or length",
                    ));
                }
                z.to_vec()
            }
            _ => (0..dev.channels)
                .map(|channel| Zone {
                    name: channel_name(dev.channels, channel),
                    leds: default_leds,
                })
                .collect(),
        };
        let channel_counts: Vec<usize> = zones_out.iter().map(|z| z.leds).collect();
        let total: usize = channel_counts.iter().sum();
        if total == 0 || total > limit {
            return Err(err(format!("DeepRGB frame must have 1 to {limit} LEDs")));
        }
        // One row per channel, so effects run along the strips.
        let width = channel_counts.iter().copied().max().unwrap_or(0);
        let leds = zones_out
            .iter()
            .enumerate()
            .flat_map(|(row, zone)| {
                (0..zone.leds).map(move |n| Led {
                    name: format!("{}, LED {}", zone.name, n),
                    pos: (n as u16, row as u16),
                })
            })
            .collect();
        let channel_counts_len = channel_counts.len();
        self.channel_counts = channel_counts;
        self.version = dev.version;
        Ok(Capabilities {
            name: "DRGB".into(),
            kind: DeviceKind::LightingController,
            layout: LedLayout {
                width: width as u16,
                height: channel_counts_len as u16,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: zones_out,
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
        if self.channel_counts.is_empty() {
            return Err(err("DeepRGB module is not initialized"));
        }
        let total: usize = self.channel_counts.iter().sum();
        if colors.len() != total {
            return Err(err("invalid DeepRGB frame length"));
        }
        for packet in report::frames(self.version, &self.channel_counts, colors) {
            h.write(&packet).map_err(err)?;
        }
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        Ok(())
    }
}
#[cfg(test)]
mod tests;
