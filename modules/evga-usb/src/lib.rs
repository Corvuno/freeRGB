// SPDX-License-Identifier: GPL-2.0-or-later
//! EVGA USB: Direct mode of the Z15 and Z20 keyboards and the X12 mouse. The
//! X20 is listed but not driven.
pub mod devices_table;
pub mod keys;
pub mod table;
pub mod x12;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
pub const MODULE_ID: &str = "evga-usb";
pub const REPORT_LEN: usize = 792;
const Z15_LEDS: usize = 108;

fn err(message: impl Into<String>) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

/// `EVGAKeyboardController::SetLedsDirect`
pub fn direct_report(colors: &[Rgb]) -> [u8; REPORT_LEN] {
    let mut report = [0u8; REPORT_LEN];
    report[..4].copy_from_slice(&[0x06, 0xea, 0x02, 0x01]);
    for (&(slot, ..), c) in keys::KEYS.iter().zip(colors) {
        let at = 8 + usize::from(slot) * 4;
        report[at..at + 4].copy_from_slice(&[0xff, c.r, c.g, c.b]);
    }
    report[7] = report[8..].iter().fold(0u8, |sum, &b| sum.wrapping_sub(b));
    report
}

#[derive(Default)]
pub struct Evga {
    leds: usize,
    x12: Option<x12::State>,
}

impl Module for Evga {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "EVGAUSBController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.leds = 0;
        self.x12 = None;
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        if i.pid == x12::PID {
            self.x12 = Some(x12::State::default());
            self.leds = x12::LEDS.len();
            return Ok(x12::capabilities(id.model.unwrap_or_default()));
        }
        let z20 = matches!(i.pid, 0x260a | 0x2610);
        self.leds = if z20 { keys::KEYS.len() } else { Z15_LEDS };
        let mut zones = vec![("Keyboard", Z15_LEDS)];
        if z20 {
            zones.extend([
                ("Right Side LEDs", 9),
                ("Left Side LEDs", 9),
                ("Macro Keys", 6),
            ]);
        }
        Ok(Capabilities {
            name: id.model.unwrap_or_default(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: 21,
                height: if z20 { 9 } else { 6 },
                leds: keys::KEYS[..self.leds]
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: zones
                .into_iter()
                .map(|(name, leds)| Zone {
                    name: name.into(),
                    leds,
                })
                .collect(),
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.leds == 0 || colors.len() != self.leds {
            return Err(err("invalid EVGA frame"));
        }
        match &mut self.x12 {
            Some(state) => state.frame(colors, hid)?,
            None => {
                hid.send_feature(&direct_report(colors))?;
            }
        }
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.leds = 0;
        Ok(())
    }
}
#[cfg(test)]
mod tests;
