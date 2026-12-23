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
pub const MODULE_ID: &str = "nollie";
#[derive(Default)]
pub struct Nollie {
    pid: u16,
    channels: Vec<usize>,
    /// Wire channel of each output; empty for the 65-byte devices.
    map: &'static [u8],
    active: bool,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
/// upstream: NollieController.cpp NollieController::GetChannelName
fn channel_name(channel: usize) -> String {
    if channel > 27 {
        format!("Channel EXT {}", channel + 1 - 28)
    } else if channel > 21 {
        format!("Channel GPU {}", channel + 1 - 22)
    } else if channel > 15 {
        format!("Channel ATX {}", channel + 1 - 16)
    } else {
        format!("Channel {}", channel + 1)
    }
}
impl Module for Nollie {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "NollieController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        z: Option<&[Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let (d, _name, _) =
            table::device_with_name(i).ok_or_else(|| err("unsupported Nollie device"))?;
        self.active = false;
        self.pid = d.pid;
        self.map = report::channel_map(d.vid, d.pid);
        // Upstream starts channels empty; light what fits into one frame.
        let default = d.leds.min(MAX_LEDS / d.channels);
        self.channels = z
            .map(|x| x.iter().map(|q| q.leds).collect())
            .unwrap_or_else(|| vec![default; d.channels]);
        if self.channels.len() != d.channels
            || self.channels.iter().any(|&n| n > d.leds)
            || self.channels.iter().sum::<usize>() > MAX_LEDS
        {
            return Err(err("Nollie zones do not fit the device's channels"));
        }
        // `DeviceConfigureZone`, only for configured zones of the 32CH.
        if z.is_some() && (d.vid, d.pid) == (0x3061, 0x4714) {
            h.write(&report::mos(self.channels[26] <= 20))?;
        }
        self.active = true;
        let width = self.channels.iter().copied().max().unwrap_or(0);
        let mut leds = Vec::new();
        let mut zones = Vec::new();
        for (c, n) in self.channels.iter().enumerate() {
            let cname = channel_name(c);
            zones.push(Zone {
                name: cname.clone(),
                leds: *n,
            });
            for k in 0..*n {
                leds.push(Led {
                    name: format!("{}, LED {}", cname, k + 1),
                    pos: (k as u16, c as u16),
                });
            }
        }
        Ok(Capabilities {
            name: table::identify(i).model.unwrap_or_else(|| "Nollie".into()),
            kind: DeviceKind::LightingController,
            layout: LedLayout {
                width: width as u16,
                height: d.channels as u16,
                leds,
            },
            firmware: None,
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
    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active {
            return Err(err("Nollie module is not initialized"));
        }
        if c.len() != self.channels.iter().sum::<usize>() {
            return Err(err("invalid Nollie frame"));
        }
        let mut off = 0;
        let outputs: Vec<&[Rgb]> = self
            .channels
            .iter()
            .map(|&n| {
                off += n;
                &c[off - n..off]
            })
            .collect();
        if self.map.is_empty() {
            for (ch, colors) in outputs.iter().enumerate() {
                for (chunk_idx, chunk) in colors.chunks(21).enumerate() {
                    h.write(&report::fixed(self.pid, ch, chunk_idx, chunk))?;
                }
            }
            h.write(&report::update())?;
        } else {
            // In wire order; 15 and 31 are sent even when empty, their flag
            // byte makes the controller show what it received.
            let mut order: Vec<(u8, &[Rgb])> = self.map.iter().copied().zip(outputs).collect();
            order.sort_by_key(|&(wire, _)| wire);
            for (wire, colors) in order {
                let flag = match wire {
                    15 => 1,
                    31 => 2,
                    _ => 0,
                };
                if flag == 0 && colors.is_empty() {
                    continue;
                }
                h.write(&report::high_speed(wire.into(), colors, flag))?;
                if flag != 0 {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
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
