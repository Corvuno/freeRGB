// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master MK750, CK552, SK620, SK622, SK652 and SK653 keyboards (upstream `CMKeyboardV2Controller`).
//! Construction reads the firmware string to choose the ANSI, ISO or JIS layout. Every frame repeats the
//! per-model init packets, as upstream `SetLeds` does, then sends the colour map and an apply packet.
//! No save or profile command is sent.
pub mod layouts;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-keyboard-v2";

#[derive(Default)]
pub struct CoolerMasterKeyboardV2 {
    pid: u16,
    /// LED values in frame order (upstream `leds[i].value`).
    values: Vec<u8>,
    ready: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// upstream `SendCommand`: write one 65-byte packet, then read the reply.
fn ask(h: &mut dyn Hid, packet: &[u8]) -> Result<Vec<u8>, ModuleError> {
    h.write(packet).map_err(err)?;
    Ok(h.read(report::PACKET, report::TIMEOUT_MS)
        .unwrap_or_default())
}

impl Module for CoolerMasterKeyboardV2 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMKeyboardV2Controller".into(),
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
        let Some(name) = id.model.clone() else {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        };
        // upstream _GetFirmwareVersion: control mode 0x00, then the version request
        ask(h, &report::control_mode(0x00))?;
        let reply = ask(h, &report::firmware_request())?;
        let product = i.product.as_deref().unwrap_or("");
        let layout = report::apply_product_override(report::layout_from_firmware(&reply), product);
        let board = layouts::BOARDS
            .iter()
            .find(|b| b.pid == i.pid && b.layout == layout)
            .ok_or_else(|| err("no keyboard table for this PID and layout"))?;
        self.pid = i.pid;
        self.values = board.keys.iter().map(|k| k.0).collect();
        let leds: Vec<Led> = board
            .keys
            .iter()
            .map(|k| Led {
                name: k.3.into(),
                pos: (k.1 as u16, k.2 as u16),
            })
            .collect();
        self.ready = true;
        Ok(Capabilities {
            name,
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: board.width as u16,
                height: board.height as u16,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != self.values.len() {
            return Err(err("invalid keyboard frame"));
        }
        let init =
            report::per_frame_init(self.pid).ok_or_else(|| err("no init sequence for this PID"))?;
        let by_value = report::by_value(&self.values, colors);
        // upstream SetLeds: manual colour control, Initialize, colour map, apply (not save)
        ask(h, &report::control_mode(0x05))?;
        for p in &init {
            ask(h, p)?;
        }
        for p in report::colour_packets(&by_value) {
            ask(h, &p)?;
        }
        ask(h, &report::apply())?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream CMKeyboardV2Controller has no shutdown write
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
