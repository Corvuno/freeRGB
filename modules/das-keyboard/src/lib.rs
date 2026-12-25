// SPDX-License-Identifier: GPL-2.0-or-later
//! Das Keyboard Q4, Q5 and Q5S (per-key direct mode, modern feature transfer).
//!
//! Ported from OpenRGB `DasKeyboardController.cpp` and
//! `RGBController_DasKeyboard.cpp` at the pinned commit. Known differences:
//! the traditional 8-byte transfer fallback is not ported (only the modern
//! transfer); the handshake is bounded to three attempts and reads to 64
//! reports, where upstream loops until the device answers; a 1 ms pause
//! stands in for upstream's 0.3 ms pause; positions come from the US matrix.
pub mod devices_table;
pub mod layout;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "das-keyboard";
/// Upstream `zone_sizes`: 131 keys, index 130 is the Q button.
pub const LED_COUNT: usize = 131;
/// Upstream `DAS_KEYBOARD_MODE_DIRECT`.
const MODE_DIRECT: u8 = 0x01;
const MAX_REPORTS: usize = 64;

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct A {
    active: bool,
    last: Vec<Option<Rgb>>,
    firmware: Option<String>,
}

impl A {
    fn send(&mut self, payload: &[u8], h: &mut dyn Hid) -> Result<(), ModuleError> {
        h.send_feature(&report::feature(payload)).map_err(err)?;
        h.delay_ms(1).map_err(err)?;
        Ok(())
    }

    /// Upstream ReceiveData: read 8-byte reports while the flag byte is set.
    fn receive(&mut self, h: &mut dyn Hid) -> Option<Vec<u8>> {
        let mut reports = Vec::new();
        loop {
            if reports.len() >= MAX_REPORTS {
                return None;
            }
            let r = h.get_feature(&[0x01], 8).ok()?;
            if r.len() < 8 {
                return None;
            }
            let mut rep = [0u8; 8];
            rep.copy_from_slice(&r[..8]);
            if rep[0] == 0 {
                break;
            }
            reports.push(rep);
        }
        report::parse_reply(&reports)
    }
}

impl freergb_module_api::sdk::Module for A {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "DasKeyboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[freergb_module_api::Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(err("this Das Keyboard is not supported"));
        }
        // upstream SendInitialize: handshake; the version text starts 2 bytes
        // after the payload start (usb_buf[2] of the reply buffer).
        let mut payload = None;
        for _ in 0..3 {
            self.send(&report::init(), h)?;
            if let Some(p) = self.receive(h) {
                payload = Some(p);
                break;
            }
        }
        let payload = payload.ok_or_else(|| err("Das Keyboard did not answer the handshake"))?;
        let version: &[u8] = payload.get(2..).unwrap_or(&[]);
        let version: Vec<u8> = version.iter().take_while(|b| **b != 0).copied().collect();
        // upstream GetLayoutString: text shorter than 17 makes the detector drop the device.
        if version.len() < 17 {
            return Err(err(
                "Das Keyboard firmware text too short; device refused as upstream does",
            ));
        }
        // upstream GetVersionString: "V" + bytes 6..8 + "." + bytes 15..17 + ".0"
        let firmware = format!(
            "V{}.{}.0",
            String::from_utf8_lossy(&version[6..8]),
            String::from_utf8_lossy(&version[15..17])
        );
        self.firmware = Some(firmware.clone());
        self.active = true;
        self.last = vec![None; LED_COUNT];
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Das Keyboard".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: layout::WIDTH,
                height: layout::HEIGHT,
                leds: (0..LED_COUNT)
                    .map(|n| Led {
                        name: format!("Key {n}"),
                        pos: layout::POS[n],
                    })
                    .collect(),
            },
            firmware: Some(firmware),
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || c.len() != LED_COUNT {
            return Err(err("invalid Das Keyboard frame"));
        }
        // upstream DeviceUpdateZoneLEDs: send changed keys, then one apply.
        for (key, color) in c.iter().enumerate() {
            if self.last[key] == Some(*color) {
                continue;
            }
            let p = report::colour(key as u8, MODE_DIRECT, color.r, color.g, color.b);
            self.send(&p, h)?;
            self.last[key] = Some(*color);
        }
        self.send(&report::apply(), h)?;
        let _ = self.receive(h);
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // upstream has no colour restore on exit.
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
