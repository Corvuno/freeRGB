// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master MasterKeys Pro S, Pro L and Pro L White (upstream `CMKeyboardV1Controller`).
//! Construction reads the firmware string to pick the ANSI, ISO or JIS layout. Each frame switches to
//! manual control and writes eight 65-byte packets with 16 keys each. No save command is sent.
pub mod layouts;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-keyboard-v1";

#[derive(Default)]
pub struct CoolerMasterKeyboardV1 {
    /// LED values in frame order (upstream `leds[i].value`).
    values: Vec<u8>,
    ready: bool,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for CoolerMasterKeyboardV1 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CMKeyboardV1Controller".into(),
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
        // upstream _GetFirmwareVersion: SetControlMode(MODE_FIRMWARE), then read the version string
        h.write(&report::control_mode(0x00)).map_err(err)?;
        let _ = h.read(report::PACKET, report::TIMEOUT_MS);
        h.write(&report::firmware_request()).map_err(err)?;
        let reply = h
            .read(report::PACKET, report::TIMEOUT_MS)
            .unwrap_or_default();
        let layout = report::layout_from_firmware(&reply);

        let board = layouts::BOARDS
            .iter()
            .find(|b| b.pid == i.pid && b.layout == layout)
            .ok_or_else(|| err("no keyboard table for this PID and layout"))?;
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
        // upstream SetLeds: manual control first, then the eight packets
        h.write(&report::control_mode(0x02)).map_err(err)?;
        let _ = h.read(report::PACKET, report::TIMEOUT_MS);
        let by_value = report::by_value(&self.values, colors);
        for packet in report::frame(&by_value) {
            h.write(&packet).map_err(err)?;
            let _ = h.read(report::PACKET, report::TIMEOUT_MS);
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream CMKeyboardV1Controller::Shutdown is empty
        self.ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
