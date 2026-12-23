// SPDX-License-Identifier: GPL-2.0-or-later
//! Mountain Everest keyboard: direct colours for keys, numpad and edge lights.
//!
//! The first frame goes out as OpenRGB's "Custom" mode does (start, colours,
//! finish), later ones as its "Direct" mode: only the packets that changed.
//! Nothing is saved to the keyboard. The display dial's colour is part of the
//! saved configuration upstream, so it is not driven here.
pub mod devices_table;
pub mod layout_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "mountain-keyboard";
const PACKET_DELAY_MS: u64 = 5;
const COMMAND_DELAY_MS: u64 = 10;

type Buffers = ([u8; report::KEY_BYTES], [u8; report::EDGE_BYTES]);

#[derive(Default)]
pub struct MountainKeyboard {
    active: bool,
    /// Colours the keyboard has accepted; `None` until the first frame.
    sent: Option<Buffers>,
}

fn write(h: &mut dyn Hid, report: &report::Report, delay_ms: u64) -> Result<(), ModuleError> {
    h.write(report)?;
    h.delay_ms(delay_ms)
}

/// Sends the 57-byte pieces of `data`, skipping those equal to `sent`.
fn stream(
    h: &mut dyn Hid,
    build: fn(usize, &[u8]) -> report::Report,
    data: &[u8],
    sent: Option<&[u8]>,
) -> Result<(), ModuleError> {
    for (n, piece) in data.chunks(report::PAYLOAD_LEN).enumerate() {
        let from = n * report::PAYLOAD_LEN;
        if sent.is_some_and(|s| &s[from..from + piece.len()] == piece) {
            continue;
        }
        write(h, &build(n, piece), PACKET_DELAY_MS)?;
    }
    Ok(())
}

fn finish(h: &mut dyn Hid) -> Result<(), ModuleError> {
    (0..3).try_for_each(|step| write(h, &report::finish(step), COMMAND_DELAY_MS))
}

impl Module for MountainKeyboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "MountainKeyboardController".into(),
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
        self.sent = None;
        // Upstream waits 200 ms after a mode change; one delay call allows 100.
        write(h, &report::select_custom(), 100)?;
        h.delay_ms(100)?;
        self.active = true;

        let leds: Vec<Led> = report::leds()
            .map(|&(name, _, x, y)| Led {
                name: name.into(),
                pos: (x, y),
            })
            .collect();
        let main = layout_table::KEYS.len() + report::ISO_KEYS.len();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Mountain Everest".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: leds.iter().map(|l| l.pos.0).max().unwrap_or(0) + 1,
                height: leds.iter().map(|l| l.pos.1).max().unwrap_or(0) + 1,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![
                Zone {
                    name: "Keys".into(),
                    leds: main,
                },
                Zone {
                    name: "Edge lights".into(),
                    leds: layout_table::EDGES.len(),
                },
            ],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != report::led_count() {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "invalid Mountain Everest frame",
            ));
        }
        let next = report::buffers(colors);
        // Taken, not borrowed: after a failed write the next frame is a full one.
        match self.sent.take() {
            Some((keys, edges)) => {
                stream(h, report::keys, &next.0, Some(&keys))?;
                stream(h, report::edges, &next.1, Some(&edges))?;
            }
            None => {
                write(h, &report::start(), COMMAND_DELAY_MS)?;
                stream(h, report::keys, &next.0, None)?;
                finish(h)?;
                write(h, &report::start(), COMMAND_DELAY_MS)?;
                stream(h, report::edges, &next.1, None)?;
                finish(h)?;
            }
        }
        self.sent = Some(next);
        Ok(())
    }

    fn shutdown(&mut self, color: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let result = match color {
            Some(c) if self.active => self.frame(&vec![c; report::led_count()], h),
            _ => Ok(()),
        };
        self.active = false;
        result
    }
}

#[cfg(test)]
mod tests;
