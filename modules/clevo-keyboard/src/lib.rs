// SPDX-License-Identifier: GPL-2.0-or-later
//! Clevo laptop keyboards with an ITE 8291 or ITE 829x controller, per-key
//! direct colour only. Ported from OpenRGB `ClevoKeyboardController` at
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac. The BIOS save command and the
//! firmware effects are never sent.
pub mod layout;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "clevo-keyboard";
pub const VID: u16 = 0x048D;
pub const PID_8291: u16 = 0x600B;
pub const PID_829X: u16 = 0x8910;
const ROWS: usize = 6;
const COLS_8291: usize = 21;
const COLS_829X: usize = 20;

pub fn device_list() -> serde_json::Value {
    serde_json::json!([
        {"name":"Clevo Keyboard (ITE 8291)","vid":VID,"pid":PID_8291,"kind":"keyboard","interface":null,"usage_page":0xFF03},
        {"name":"Clevo Keyboard (ITE 829x)","vid":VID,"pid":PID_829X,"kind":"keyboard","interface":null,"usage_page":0xFF89},
    ])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chip {
    Ite8291,
    Ite829x,
}

impl Chip {
    pub fn keys(self) -> &'static [layout::Key] {
        match self {
            Chip::Ite8291 => &layout::ITE8291,
            Chip::Ite829x => &layout::ITE829X,
        }
    }
    fn matrix(self) -> (u16, u16) {
        match self {
            Chip::Ite8291 => (layout::ITE8291_WIDTH.into(), layout::ITE8291_HEIGHT.into()),
            Chip::Ite829x => (layout::ITE829X_WIDTH.into(), layout::ITE829X_HEIGHT.into()),
        }
    }
}

fn chip(i: &InterfaceInfo) -> Option<Chip> {
    match (i.vid, i.pid, i.usage_page, i.usage) {
        (VID, PID_8291, 0xFF03, 0x01) => Some(Chip::Ite8291),
        (VID, PID_829X, 0xFF89, 0xCC) => Some(Chip::Ite829x),
        _ => None,
    }
}

/// Colour per LED value; values without a key stay black.
fn slots(chip: Chip, colors: &[Rgb]) -> [Rgb; 256] {
    let mut slots = [Rgb::default(); 256];
    for (&(value, ..), &color) in chip.keys().iter().zip(colors) {
        slots[usize::from(value)] = color;
    }
    slots
}

/// `SendColors` for ITE 8291: a mode report, then per row one row report and
/// one data write holding all blue, all green and all red bytes.
fn send_8291(colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let slots = slots(Chip::Ite8291, colors);
    hid.send_feature(&[0x08, 0x02, 0x33, 0x00, 0x32, 0x00, 0x00, 0x00])?;
    for row in 0..ROWS {
        hid.send_feature(&[0x16, 0x00, row as u8, 0x00, 0x00, 0x00, 0x00, 0x00])?;
        let mut data = [0u8; 65];
        for col in 0..COLS_8291 {
            let c = slots[row * COLS_8291 + col];
            data[2 + col] = c.b;
            data[2 + COLS_8291 + col] = c.g;
            data[2 + COLS_8291 * 2 + col] = c.r;
        }
        hid.write(&data)?;
    }
    Ok(())
}

/// `SendColors` for ITE 829x: brightness, then one report per LED.
fn send_829x(colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let slots = slots(Chip::Ite829x, colors);
    // Upstream's Direct mode: brightness at its maximum (10), speed 0.
    hid.send_feature(&[0xCC, 0x09, 0x0A, 0x00, 0x00, 0x00])?;
    for row in 0..ROWS {
        for col in 0..COLS_829X {
            let id = ((row << 5) | col) as u8;
            let c = slots[usize::from(id)];
            hid.send_feature(&[0xCC, 0x01, id, c.r, c.g, c.b])?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Device {
    chip: Option<Chip>,
    sent: Option<Vec<Rgb>>,
}

impl Module for Device {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "ClevoKeyboardController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let supported = chip(i).is_some();
        Identification {
            supported,
            model: chip(i).map(|c| {
                match c {
                    Chip::Ite8291 => "Clevo Keyboard (ITE 8291)",
                    Chip::Ite829x => "Clevo Keyboard (ITE 829x)",
                }
                .into()
            }),
            kind: supported.then_some(DeviceKind::Keyboard),
            reason: (!supported).then(|| "not a Clevo keyboard lighting interface".into()),
        }
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.chip = None;
        self.sent = None;
        let id = self.identify(i);
        let Some(chip) = chip(i) else {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        };
        self.chip = Some(chip);
        let (width, height) = chip.matrix();
        Ok(Capabilities {
            name: id.model.unwrap_or_default(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width,
                height,
                leds: chip
                    .keys()
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: chip.keys().len(),
            }],
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let chip = match self.chip {
            Some(c) if colors.len() == c.keys().len() => c,
            _ => {
                return Err(ModuleError::new(
                    ErrorCode::Protocol,
                    "invalid Clevo keyboard frame",
                ))
            }
        };
        // One frame is up to 121 reports, so unchanged colours are not resent.
        if self.sent.as_deref() == Some(colors) {
            return Ok(());
        }
        self.sent = None;
        match chip {
            Chip::Ite8291 => send_8291(colors, hid)?,
            Chip::Ite829x => send_829x(colors, hid)?,
        }
        self.sent = Some(colors.to_vec());
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.chip = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
