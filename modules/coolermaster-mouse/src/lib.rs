// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master MM530, MM720 and MM730 mice: direct colour (upstream `CMMMController`).
//! The constructor sends one init packet and waits for the reply. Each frame is one direct
//! colour packet, with a read after the write. No save packet is ever sent.
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};
use table::Model;

pub const MODULE_ID: &str = "coolermaster-mouse";

#[derive(Default)]
pub struct CoolerMasterMouse {
    model: Option<Model>,
    has_buttons: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for CoolerMasterMouse {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMMMController".into(),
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
        let Some((_, model)) = table::model(i.pid) else {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        };
        // upstream SendInitPacket: write, then read with the interrupt timeout (reply ignored)
        h.write(&report::init()).map_err(err)?;
        let _ = h.read(report::PACKET, report::TIMEOUT_MS);
        // upstream enters custom mode before direct colours; the MM711 controller does not
        if model != Model::Mm711 {
            for p in report::custom_mode(model) {
                h.write(&p).map_err(err)?;
                let _ = h.read(report::PACKET, report::TIMEOUT_MS);
            }
        }
        // upstream: MM530 has buttons, the 7xx mice do not show a buttons LED
        let has_buttons = model == Model::Mm530;
        self.model = Some(model);
        self.has_buttons = has_buttons;

        let (width, leds) = match model {
            Model::Mm530 => (
                1,
                vec![
                    led("Scroll Wheel", 0, 0),
                    led("Buttons", 0, 1),
                    led("Logo", 0, 2),
                ],
            ),
            Model::Mm7xx => (1, vec![led("Scroll Wheel", 0, 0), led("Logo", 0, 1)]),
            Model::Mm711 => (
                1,
                vec![led("Scroll Wheel LED", 0, 0), led("Logo LED", 0, 1)],
            ),
        };
        let height = leds.len() as u16;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Cooler Master mouse".into()),
            kind: DeviceKind::Mouse,
            layout: LedLayout {
                width,
                height,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(model) = self.model else {
            return Err(err("mouse not initialised"));
        };
        // upstream DeviceUpdateLEDs: colours in LED order; the 7xx mice get black buttons
        let expected = if self.has_buttons { 3 } else { 2 };
        if colors.len() != expected {
            return Err(err("invalid Cooler Master mouse frame"));
        }
        let black = Rgb { r: 0, g: 0, b: 0 };
        let (wheel, buttons, logo) = if self.has_buttons {
            (colors[0], colors[1], colors[2])
        } else {
            (colors[0], black, colors[1])
        };
        h.write(&report::direct(model, wheel, buttons, logo))
            .map_err(err)?;
        let _ = h.read(report::PACKET, report::TIMEOUT_MS);
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.model = None;
        Ok(())
    }
}

fn led(name: &str, x: u16, y: u16) -> Led {
    Led {
        name: name.into(),
        pos: (x, y),
    }
}

#[cfg(test)]
mod tests;
