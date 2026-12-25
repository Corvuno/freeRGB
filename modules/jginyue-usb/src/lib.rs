// SPDX-License-Identifier: GPL-2.0-or-later
//! JGINYUE USB ARGB controller, ported from OpenRGB
//! `JGINYUEInternalUSBController` at bbc77470a7cba56af60989e54ba910d5ac66a3ac.
//! Direct colours only.

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "jginyue-usb";
pub const VID: u16 = 0x0416;
pub const PID: u16 = 0xA125;
pub const HEADERS: usize = 2;
/// The count cannot be read back, so each header gets upstream's maximum.
pub const LEDS_PER_HEADER: usize = 100;
pub const FRAME_LEN: usize = 302;
const COMMAND_LEN: usize = 16;
const NAME: &str = "JGINYUE Internal USB Controller";

pub fn device_list() -> serde_json::Value {
    serde_json::json!([{"name":NAME,"vid":VID,"pid":PID,"kind":"lighting_controller","interface":null,"usage_page":null}])
}

fn command(body: &[u8]) -> [u8; COMMAND_LEN] {
    let mut p = [0; COMMAND_LEN];
    p[..body.len()].copy_from_slice(body);
    p
}

/// Header setup: LED count, red/green order 1, direction 0, direct control on.
pub fn setup_report(header: u8) -> [u8; COMMAND_LEN] {
    command(&[0x05, header, LEDS_PER_HEADER as u8, 0x01, 0x00, 0x01])
}

pub fn color_report(header: u8, colors: &[Rgb]) -> [u8; FRAME_LEN] {
    let mut p = [0; FRAME_LEN];
    p[0] = 0x04;
    p[1] = header;
    for (slot, c) in p[2..].as_chunks_mut::<3>().0.iter_mut().zip(colors) {
        slot.copy_from_slice(&[c.r, c.g, c.b]);
    }
    p
}

#[derive(Default)]
pub struct Device {
    active: bool,
    /// Last colours per header; `None` until the header is set up.
    sent: [Option<Vec<Rgb>>; HEADERS],
}

impl Module for Device {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "JGINYUEInternalUSBController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        // Upstream registers no interface or usage filter.
        let supported = i.vid == VID && i.pid == PID;
        Identification {
            supported,
            model: supported.then(|| NAME.into()),
            kind: supported.then_some(DeviceKind::LightingController),
            reason: (!supported).then(|| "not the JGINYUE USB controller".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = self.identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        *self = Self::default();
        // Upstream's version query. Nothing else is written without its answer.
        hid.write(&command(&[0x01, 0xA0]))?;
        let answer = hid.read(COMMAND_LEN, 1000)?;
        if answer.len() < 4 || answer[..2] != [0x01, 0x5A] {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "no version from the JGINYUE controller",
            ));
        }
        self.active = true;
        let zones: Vec<String> = (1..=HEADERS)
            .map(|n| format!("Addressable RGB Header {n}"))
            .collect();
        Ok(Capabilities {
            name: NAME.into(),
            kind: DeviceKind::LightingController,
            layout: LedLayout {
                width: LEDS_PER_HEADER as u16,
                height: HEADERS as u16,
                leds: zones
                    .iter()
                    .enumerate()
                    .flat_map(|(y, zone)| {
                        (0..LEDS_PER_HEADER).map(move |x| Led {
                            name: format!("{zone}, LED {}", x + 1),
                            pos: (x as u16, y as u16),
                        })
                    })
                    .collect(),
            },
            firmware: Some(format!("{}.{}", answer[2], answer[3])),
            restore: Restore::LastFrame,
            zones: zones
                .into_iter()
                .map(|name| Zone {
                    name,
                    leds: LEDS_PER_HEADER as _,
                })
                .collect(),
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != HEADERS * LEDS_PER_HEADER {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "invalid JGINYUE frame",
            ));
        }
        for (n, part) in colors.as_chunks::<LEDS_PER_HEADER>().0.iter().enumerate() {
            if self.sent[n].as_deref() == Some(part) {
                continue;
            }
            let header = n as u8 + 1;
            if self.sent[n].take().is_none() {
                hid.write(&setup_report(header))?;
            }
            hid.send_feature(&color_report(header, part))?;
            self.sent[n] = Some(part.to_vec());
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
