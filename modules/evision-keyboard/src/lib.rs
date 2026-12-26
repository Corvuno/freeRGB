// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod report;
pub mod table;
pub mod v2;
pub mod v2_layout;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
pub const MODULE_ID: &str = "evision-keyboard";
#[derive(Default)]
pub struct EVision {
    /// V2 keyboards: their key table and colour map size.
    v2: Option<(&'static [v2_layout::Key], usize)>,
    active: bool,
    leds: usize,
    /// V2: colours were sent since the last tick.
    frame_seen: bool,
    /// V2: the keyboard is showing our colours.
    streaming: bool,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
impl Module for EVision {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "EVisionKeyboardController".into(),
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
        self.active = false;
        self.v2 = None;
        self.streaming = false;
        let id = table::identify(i);
        if !id.supported {
            return Err(err(id
                .reason
                .unwrap_or_else(|| "unsupported EVision device".into())));
        }
        if let Some(keys) = table::v2_keys(i) {
            let map_size = v2::map_size(hid)?;
            if keys.iter().any(|k| usize::from(k.0) >= map_size) {
                return Err(err(
                    "the keyboard's colour map is smaller than its key table",
                ));
            }
            self.v2 = Some((keys, map_size));
            self.leds = keys.len();
            self.active = true;
            return Ok(Capabilities {
                name: id.model.unwrap_or_else(|| "EVision Keyboard".into()),
                kind: DeviceKind::Keyboard,
                layout: LedLayout {
                    width: 21,
                    height: 6,
                    leds: keys
                        .iter()
                        .map(|&(_, x, y, name)| Led {
                            name: name.into(),
                            pos: (x.into(), y.into()),
                        })
                        .collect(),
                },
                firmware: None,
                restore: Restore::Firmware,
                zones: vec![Zone {
                    name: "Keyboard".into(),
                    leds: keys.len(),
                }],
            });
        }
        // upstream: RGBController_EVisionKeyboard.cpp SetupZones: one 126-LED
        // keyboard zone in a 6x23 matrix (12 blank cells).
        self.leds = 126;
        self.active = true;
        let mut fallback = table::PositionMap::new();
        let leds = (0..126u16)
            .map(|n| {
                let pos = table::v1_position(n)
                    .or_else(|| fallback.next_free())
                    .unwrap_or(((n % 23), (n / 23)));
                Led {
                    name: format!("Keyboard LED {n}"),
                    pos,
                }
            })
            .collect();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "EVision Keyboard".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: 23,
                height: 6,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: 126,
            }],
        })
    }
    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || c.len() != self.leds {
            return Err(err("invalid EVision frame"));
        }
        if let Some((keys, map_size)) = self.v2 {
            v2::send_colors(h, keys, map_size, c)?;
            self.streaming = true;
            self.frame_seen = true;
            return Ok(());
        }
        let bytes: Vec<u8> = c.iter().flat_map(|x| [x.r, x.g, x.b]).collect();
        // upstream: EVisionKeyboardController.cpp SetKeyboardColors: sequential
        // 0x36-byte color chunks with checksums; no Begin/End packets in the flow.
        for (off, chunk) in bytes.chunks(0x36).enumerate() {
            h.write(&report::v1_colors(chunk, off * 0x36))
                .map_err(err)?;
        }
        Ok(())
    }
    fn tick_interval_ms(&self) -> Option<u64> {
        self.v2.map(|_| 500)
    }
    /// Upstream refreshes dynamic mode while no new colours arrive.
    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.active && self.streaming && !self.frame_seen {
            v2::refresh(h)?;
        }
        self.frame_seen = false;
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        if std::mem::take(&mut self.streaming) {
            v2::end(h)?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
