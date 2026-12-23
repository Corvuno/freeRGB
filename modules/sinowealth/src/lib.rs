// SPDX-License-Identifier: GPL-2.0-or-later
//! Sinowealth HID controllers.
//!
//! Only the 010C keyboards are driven: they are the one variant upstream
//! streams colours to without saving them. The other detector rows are listed
//! with the reason they stay unsupported.
pub mod devices_table;
pub mod keyboards;
pub mod table;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use keyboards::{Keyboard, KEYBOARDS};

pub const MODULE_ID: &str = "sinowealth";
pub const REPORT_LEN: usize = 520;
/// Asks for the configuration that carries the model id (`DetectSinowealthKeyboard10c`).
const MODEL_QUERY: [u8; 7] = [0x06, 0x82, 0x01, 0x00, 0x01, 0x00, 0x06];
const MODEL_ID_AT: usize = 13;

fn err(message: impl Into<String>) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

/// `SinowealthKeyboard10cController::SetLEDsDirect`; colours are in key order.
pub fn direct_report(keyboard: &Keyboard, colors: &[Rgb]) -> [u8; REPORT_LEN] {
    let mut report = [0u8; REPORT_LEN];
    report[..8].copy_from_slice(&[0x06, 0x08, 0x00, 0x00, 0x01, 0x00, 0x7A, 0x01]);
    for (&(index, ..), c) in keyboard.keys.iter().zip(colors) {
        let at = 8 + usize::from(index) * 3;
        report[at..at + 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    report
}

#[derive(Default)]
pub struct Sinowealth {
    keyboard: Option<&'static Keyboard>,
}

impl Module for Sinowealth {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "SinowealthController".into(),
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
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        self.keyboard = None;
        let mut query = [0u8; REPORT_LEN];
        query[..MODEL_QUERY.len()].copy_from_slice(&MODEL_QUERY);
        hid.send_feature(&query)?;
        let answer = hid.get_feature(&[0x06], REPORT_LEN)?;
        let model = *answer
            .get(MODEL_ID_AT)
            .ok_or_else(|| err("short answer to the model query"))?;
        // The product id is shared between many boards: without a known model
        // id nothing more is sent.
        let keyboard = KEYBOARDS
            .iter()
            .find(|k| k.model_id == model)
            .ok_or_else(|| {
                ModuleError::new(
                    ErrorCode::Unsupported,
                    format!("unknown Sinowealth keyboard model {model:#04x}"),
                )
            })?;
        self.keyboard = Some(keyboard);
        Ok(Capabilities {
            name: keyboard.name.into(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: keyboard.width,
                height: keyboard.height,
                leds: keyboard
                    .keys
                    .iter()
                    .map(|&(_, x, y, name)| Led {
                        name: name.into(),
                        pos: (x.into(), y.into()),
                    })
                    .collect(),
            },
            firmware: None,
            // Without a stream of frames the keyboard leaves direct mode.
            restore: Restore::Firmware,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: keyboard.keys.len(),
            }],
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let keyboard = self
            .keyboard
            .ok_or_else(|| err("Sinowealth module is not initialized"))?;
        if colors.len() != keyboard.keys.len() {
            return Err(err("invalid Sinowealth frame length"));
        }
        hid.send_feature(&direct_report(keyboard, colors))?;
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.keyboard = None;
        Ok(())
    }
}
#[cfg(test)]
mod tests;
