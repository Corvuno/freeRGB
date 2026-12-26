// SPDX-License-Identifier: GPL-2.0-only
//! Mountain Everest 60 keyboard with the optional number pad.
//!
//! Ported from OpenRGB's `Mountain60KeyboardController` and
//! `RGBController_Mountain60Keyboard`, Copyright (C) O'D.Sæzl and the OpenRGB
//! contributors. Those files are GPL-2.0-only, and so is this module, which is
//! why it is separate from `mountain-keyboard`. Only Direct mode; the effect
//! details and save commands do not exist in this port. See PROVENANCE.md.
pub mod leds;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use leds::LEDS;

pub const MODULE_ID: &str = "mountain-everest60";
const NAME: &str = "Mountain Everest 60";
const VID: u16 = 0x3282;
/// ANSI and ISO; upstream uses the same LED table for both.
const PIDS: [u16; 2] = [0x0005, 0x0006];
const INTERFACE: i32 = 2;
const USAGE_PAGE: u16 = 0xFFFF;
const USAGE: u16 = 0x01;

const REPORT_LEN: usize = 65;
const HEADER_LEN: usize = 9;
const PAYLOAD_LEN: usize = REPORT_LEN - HEADER_LEN;

const RESET: u8 = 0x03;
const KEEP_ALIVE: u8 = 0x08;
const SELECT_MODE: u8 = 0x16;
const START_DIRECT: u8 = 0x34;
const MAP_DIRECT: u8 = 0x35;
const END_DIRECT: u8 = 0x36;
/// 4 steps of 25.
const FULL_BRIGHTNESS: u8 = 100;

pub fn list_devices() -> Vec<serde_json::Value> {
    PIDS.iter()
        .map(|pid| {
            serde_json::json!({
                "name": NAME, "kind": DeviceKind::Keyboard, "vid": VID, "pid": pid,
                "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE,
            })
        })
        .collect()
}

fn error(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn layout() -> LedLayout {
    LedLayout {
        width: 23,
        height: 7,
        leds: LEDS
            .iter()
            .map(|&(name, x, y, _)| Led {
                name: name.into(),
                pos: (x, y),
            })
            .collect(),
    }
}

/// Every command is a feature report whose answer is read and ignored.
/// `data` starts at byte 5.
fn send(hid: &mut dyn Hid, command: u8, data: &[u8]) -> Result<(), ModuleError> {
    let mut report = [0; REPORT_LEN];
    report[1..5].copy_from_slice(&[command, 0x46, 0x23, 0xEA]);
    report[5..5 + data.len()].copy_from_slice(data);
    hid.send_feature(&report)?;
    hid.get_feature(&[0], REPORT_LEN)?;
    Ok(())
}

/// `SendDirect`: LED number and colour for every LED.
fn show(colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let map: Vec<u8> = LEDS
        .iter()
        .zip(colors)
        .flat_map(|(led, c)| [led.3, c.r, c.g, c.b])
        .collect();
    send(hid, START_DIRECT, &[FULL_BRIGHTNESS, 0xC0])?;
    for part in map.chunks(PAYLOAD_LEN) {
        let full = part.len() == PAYLOAD_LEN;
        let mut data = vec![if full { 0x0E } else { 0x0A }, 0, 0, 0];
        data.extend_from_slice(part);
        data.resize(REPORT_LEN - 5, 0xFF);
        send(hid, MAP_DIRECT, &data)?;
    }
    send(hid, END_DIRECT, &[])
}

#[derive(Default)]
pub struct Everest60 {
    ready: bool,
}

impl Module for Everest60 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "MountainKeyboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let model = i.vid == VID && PIDS.contains(&i.pid);
        let supported =
            model && i.interface == INTERFACE && i.usage_page == USAGE_PAGE && i.usage == USAGE;
        Identification {
            supported,
            model: model.then(|| NAME.into()),
            kind: model.then_some(DeviceKind::Keyboard),
            reason: (!supported).then(|| "not the lighting interface of an Everest 60".into()),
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
        send(hid, RESET, &[])?;
        send(hid, SELECT_MODE, &[0x01, 0, 0, 0, 0x07])?;
        self.ready = true;
        Ok(Capabilities {
            name: NAME.into(),
            kind: DeviceKind::Keyboard,
            layout: layout(),
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: LEDS.len(),
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready {
            return Err(error("not initialized"));
        }
        if colors.len() != LEDS.len() {
            return Err(error("wrong frame size"));
        }
        show(colors, hid)
    }

    /// The keyboard needs a packet every 500 ms to keep updating its LEDs.
    fn tick_interval_ms(&self) -> Option<u64> {
        self.ready.then_some(500)
    }

    fn tick(&mut self, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        send(hid, KEEP_ALIVE, &[])
    }

    /// Nothing is saved; the stored effect returns after a power cycle.
    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(color), true) = (color, self.ready) {
            show(&[color; LEDS.len()], hid)?;
        }
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
