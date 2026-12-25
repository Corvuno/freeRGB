// SPDX-License-Identifier: GPL-2.0-or-later
//! Light&Salt keyboards and keypads.
//!
//! Ported from OpenRGB's `LightSaltController`, Copyright (C) 2024 James Buren
//! and the OpenRGB contributors. Only the Custom mode with a colour for each
//! key; the save command (`FE F0`) does not exist in this port. See
//! PROVENANCE.md.
pub mod leds;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "lightsalt";
/// The USB id belongs to STMicroelectronics and is used by many unrelated
/// products, so the product name has to match too, as in upstream.
const VID: u16 = 0x0483;
const PID: u16 = 0x5750;
const PRODUCT: &str = "Light&Salt";
const INTERFACE: i32 = 1;
const USAGE_PAGE: u16 = 0x01;
const USAGE: u16 = 0x00;

const REPORT_LEN: usize = 33;
const REPLY_LEN: usize = 32;
/// Keys in one report.
const COLUMNS: usize = 10;

struct Model {
    /// What the device answers to the class query.
    class: &'static str,
    name: &'static str,
    kind: DeviceKind,
    leds: &'static [(&'static str, u16, u16, usize, u8)],
    /// Colour sets, one for each lock and modifier state.
    sets: usize,
    rows: usize,
    size: (u16, u16),
}

const MODELS: [Model; 2] = [
    Model {
        class: "Light&Salt_keyboard1",
        name: "Light&Salt Keyboard",
        kind: DeviceKind::Keyboard,
        leds: &leds::KEYBOARD,
        sets: 4,
        rows: 9,
        size: (15, 6),
    },
    Model {
        class: "Light&Salt_KEY_PAD",
        name: "Light&Salt Keypad",
        kind: DeviceKind::Keypad,
        leds: &leds::KEYPAD,
        sets: 1,
        rows: 5,
        size: (4, 5),
    },
];

pub fn list_devices() -> Vec<serde_json::Value> {
    vec![serde_json::json!({
        "name": "Light&Salt Keyboard or Keypad", "kind": DeviceKind::Keyboard,
        "vid": VID, "pid": PID, "interface": INTERFACE, "usage_page": USAGE_PAGE,
        "usage": USAGE,
    })]
}

fn error(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn write(hid: &mut dyn Hid, data: &[u8]) -> Result<(), ModuleError> {
    let mut report = [0; REPORT_LEN];
    report[1..1 + data.len()].copy_from_slice(data);
    hid.write(&report)?;
    Ok(())
}

/// `QueryDeviceClass`: the class and the firmware version, both ending in 0.
fn query_class(hid: &mut dyn Hid) -> Result<(String, String), ModuleError> {
    write(hid, &[0xFE, 0xFF])?;
    let reply = hid.read(REPLY_LEN, 100)?;
    if reply.len() != REPLY_LEN {
        return Err(error("no answer to the class query"));
    }
    let mut parts = reply
        .split(|b| *b == 0)
        .map(|part| String::from_utf8_lossy(part).into_owned());
    Ok((
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    ))
}

/// `DeflectColor`: half way to white, for keys that a lock or modifier affects.
fn deflect(value: u8) -> u8 {
    value + ((255 - u32::from(value)) * 50 / 100) as u8
}

fn show(model: &Model, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    // The filter colour stays white, upstream's default.
    write(hid, &[0xFE, 0x04, 0xFF, 0xFF, 0xFF])?;
    for set in 0..model.sets {
        let mut buffer = vec![0; model.rows * COLUMNS * 3];
        for (color, &(.., index, deflected)) in colors.iter().zip(model.leds) {
            let mut rgb = [color.r, color.g, color.b];
            if deflected & (1 << set) != 0 {
                rgb = rgb.map(deflect);
            }
            buffer[index * 3..index * 3 + 3].copy_from_slice(&rgb);
        }
        for (row, part) in buffer.chunks(COLUMNS * 3).enumerate() {
            let mut data = vec![0x03 + set as u8, 0x01 + (row * COLUMNS) as u8];
            data.extend_from_slice(part);
            write(hid, &data)?;
        }
    }
    let mut apply = vec![0xFE, 0x01];
    apply.extend((0..model.sets).map(|set| 0x03 + set as u8));
    write(hid, &apply)
}

#[derive(Default)]
pub struct LightSalt {
    model: Option<&'static Model>,
}

impl Module for LightSalt {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LightSaltController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let model = i.vid == VID
            && i.pid == PID
            && i.product.as_deref().is_some_and(|p| p.contains(PRODUCT));
        let supported =
            model && i.interface == INTERFACE && i.usage_page == USAGE_PAGE && i.usage == USAGE;
        Identification {
            supported,
            model: model.then(|| "Light&Salt".into()),
            kind: model.then_some(DeviceKind::Keyboard),
            reason: (!supported)
                .then(|| "not the lighting interface of a Light&Salt device".into()),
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
        let (class, firmware) = query_class(hid)?;
        let model = MODELS.iter().find(|m| m.class == class).ok_or_else(|| {
            ModuleError::new(ErrorCode::Unsupported, "unknown Light&Salt device class")
        })?;
        // Full brightness, then the Custom mode.
        write(hid, &[0xFE, 0x05, 0xFF])?;
        hid.delay_ms(25)?;
        write(hid, &[0xFE, 0x03])?;
        self.model = Some(model);
        Ok(Capabilities {
            name: model.name.into(),
            kind: model.kind,
            layout: LedLayout {
                width: model.size.0,
                height: model.size.1,
                leds: model
                    .leds
                    .iter()
                    .map(|&(name, x, y, ..)| Led {
                        name: name.into(),
                        pos: (x, y),
                    })
                    .collect(),
            },
            firmware: Some(firmware).filter(|f| !f.is_empty()),
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: model.leds.len(),
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let model = self.model.ok_or_else(|| error("not initialized"))?;
        if colors.len() != model.leds.len() {
            return Err(error("wrong frame size"));
        }
        show(model, colors, hid)
    }

    /// Nothing is saved; the stored effect returns after a power cycle.
    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(color), Some(model)) = (color, self.model.take()) {
            show(model, &vec![color; model.leds.len()], hid)?;
        }
        self.model = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
