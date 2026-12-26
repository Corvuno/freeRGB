// SPDX-License-Identifier: GPL-2.0-or-later
//! Mountain Everest keyboard with its number pad and light edges.
//!
//! Ported from OpenRGB's `MountainKeyboardController` and
//! `RGBController_MountainKeyboard`, Copyright (C) 2023 Wojciech Lazarski and
//! the OpenRGB contributors. Only Direct mode; the save command does not exist
//! in this port, and neither does the display wheel colour, which upstream
//! only sends together with it. See PROVENANCE.md.
pub mod leds;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use leds::{LEDS, ZONES};

pub const MODULE_ID: &str = "mountain-keyboard";
const NAME: &str = "Mountain Everest";
const VID: u16 = 0x3282;
const PID: u16 = 0x0001;
const INTERFACE: i32 = 3;
const USAGE_PAGE: u16 = 0xFF00;
const USAGE: u16 = 0x01;

const REPORT_LEN: usize = 65;
const HEADER_LEN: usize = 8;
const PAYLOAD_LEN: usize = REPORT_LEN - HEADER_LEN;
/// Colours in the key buffer and in the edge buffer.
const KEY_COLORS: usize = 126;
const EDGE_COLORS: usize = 46;

pub fn list_devices() -> Vec<serde_json::Value> {
    vec![serde_json::json!({
        "name": NAME, "kind": DeviceKind::Keyboard, "vid": VID, "pid": PID,
        "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE,
    })]
}

fn error(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn layout() -> LedLayout {
    LedLayout {
        width: 27,
        height: 8,
        leds: LEDS
            .iter()
            .map(|&(name, x, y, _)| Led {
                name: name.into(),
                pos: (x, y),
            })
            .collect(),
    }
}

/// `SelectMode` with mode 6, the per-key mode.
fn select_mode() -> [u8; REPORT_LEN] {
    let mut report = [0; REPORT_LEN];
    report[1] = 0x14;
    report[5] = 0x01;
    report[6] = 0x06;
    report
}

/// `SendColorPacketCmd` and `SendColorEdgePacketCmd`. Upstream's Direct mode
/// has no brightness and leaves that byte 0 for the keys.
fn color_report(edge: bool, number: usize, rgb: &[u8]) -> [u8; REPORT_LEN] {
    let mut report = [0; REPORT_LEN];
    let head = if edge {
        [0x00, 0x14, 0x2D, 0x0A, 0x00, number as u8, 0xFF]
    } else {
        [0x00, 0x14, 0x2C, 0x00, 0x01, number as u8, 0x00]
    };
    report[..head.len()].copy_from_slice(&head);
    report[HEADER_LEN..HEADER_LEN + rgb.len()].copy_from_slice(rgb);
    report
}

#[derive(Default)]
pub struct MountainKeyboard {
    ready: bool,
    /// The colour buffers as last sent; `None` before the first frame.
    sent: Option<(Vec<u8>, Vec<u8>)>,
}

impl MountainKeyboard {
    /// `SendDirectColorCmd` and `SendDirectColorEdgeCmd` in quick mode: only
    /// the parts of the buffers that changed.
    fn show(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let mut keys = vec![0; KEY_COLORS * 3];
        let mut edges = vec![0; EDGE_COLORS * 3];
        let key_leds = ZONES[0].1 + ZONES[1].1;
        for (n, (color, &(.., index))) in colors.iter().zip(&LEDS).enumerate() {
            let buffer = if n < key_leds { &mut keys } else { &mut edges };
            let at = usize::from(index) * 3;
            buffer[at..at + 3].copy_from_slice(&[color.r, color.g, color.b]);
        }
        // Forgotten until everything is sent, so a failed frame is repeated.
        let before = self.sent.take();
        for (edge, buffer) in [(false, &keys), (true, &edges)] {
            let old = before.as_ref().map(|b| if edge { &b.1 } else { &b.0 });
            for (number, part) in buffer.chunks(PAYLOAD_LEN).enumerate() {
                let start = number * PAYLOAD_LEN;
                if old.is_some_and(|old| &old[start..start + part.len()] == part) {
                    continue;
                }
                hid.write(&color_report(edge, number, part))?;
                hid.delay_ms(5)?;
            }
        }
        self.sent = Some((keys, edges));
        Ok(())
    }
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
        let model = i.vid == VID && i.pid == PID;
        let supported =
            model && i.interface == INTERFACE && i.usage_page == USAGE_PAGE && i.usage == USAGE;
        Identification {
            supported,
            model: model.then(|| NAME.into()),
            kind: model.then_some(DeviceKind::Keyboard),
            reason: (!supported).then(|| "not the lighting interface of an Everest".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        if !self.identify(i).supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "unsupported device",
            ));
        }
        hid.write(&select_mode())?;
        // Upstream waits 200 ms; the host allows 100 ms per call.
        hid.delay_ms(100)?;
        hid.delay_ms(100)?;
        self.sent = None;
        self.ready = true;
        Ok(Capabilities {
            name: NAME.into(),
            kind: DeviceKind::Keyboard,
            layout: layout(),
            firmware: None,
            restore: Restore::LastFrame,
            zones: ZONES
                .iter()
                .map(|&(name, leds)| Zone {
                    name: name.into(),
                    leds,
                })
                .collect(),
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready {
            return Err(error("not initialized"));
        }
        if colors.len() != LEDS.len() {
            return Err(error("wrong frame size"));
        }
        self.show(colors, hid)
    }

    /// Nothing is saved; the stored effect returns after a power cycle.
    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(color), true) = (color, self.ready) {
            self.show(&[color; LEDS.len()], hid)?;
        }
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
