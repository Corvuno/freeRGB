// SPDX-License-Identifier: GPL-2.0-or-later
//! A4Tech Bloody module. Direct mode of the B820R keyboard (`BloodyB820RController`),
//! the four mice and the mousemat (`BloodyMouseController`), ported from OpenRGB at
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac. Simulated only.
pub mod devices_table;
pub mod mouse;
pub mod table;

use freergb_core::{LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "a4tech";
/// BLOODY_B820R_KEYCOUNT upstream.
pub const B820_KEYS: usize = 104;
const PACKET_SIZE: usize = 64;
const RGB_BUFFER_SIZE: usize = 58;
const RGB_OFFSET: usize = 6;
const MODE_BYTE: usize = 3;
const DATA_BYTE: usize = 8;
const GAIN_CONTROL: u8 = 0x01;
const RELEASE_CONTROL: u8 = 0x00;

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// `SendControlPacket`: two feature reports, the second carrying the control byte.
pub fn control_packets(data: u8) -> [Vec<u8>; 2] {
    let mut first = vec![0u8; PACKET_SIZE];
    first[..8].copy_from_slice(&[0x07, 0x03, 0x06, 0x01, 0x00, 0x00, 0x00, 0x00]);
    let mut second = first.clone();
    second[MODE_BYTE] = 0;
    second[DATA_BYTE] = data;
    [first, second]
}

/// The six feature reports of `SetLEDDirect`, in upstream send order
/// (R1, R2, G1, G2, B1, B2). `rgb` holds one (r, g, b) per key.
pub fn direct_packets(rgb: &[Rgb]) -> Vec<Vec<u8>> {
    // Command byte per report in upstream order: R1 R2 G1 G2 B1 B2.
    let cmds = [0x07u8, 0x08, 0x09, 0x0A, 0x0B, 0x0C];
    let mut out: Vec<Vec<u8>> = cmds
        .iter()
        .map(|c| {
            let mut p = vec![0u8; PACKET_SIZE];
            p[..6].copy_from_slice(&[0x07, 0x03, 0x06, *c, 0x00, 0x00]);
            p
        })
        .collect();
    for (i, c) in rgb.iter().enumerate() {
        let half = i / RGB_BUFFER_SIZE; // 0 for keys 0..58, 1 for the rest
        let idx = RGB_OFFSET + i % RGB_BUFFER_SIZE;
        out[half][idx] = c.r; // R1 or R2
        out[2 + half][idx] = c.g; // G1 or G2
        out[4 + half][idx] = c.b; // B1 or B2
    }
    out
}

/// One 64-byte feature report for the mouse direct protocol: header
/// `07 03 06 02`, then 3 bytes per LED at `3 * index + 8`.
pub fn mouse_packet(indices: &[u8], rgb: &[Rgb]) -> Vec<u8> {
    let mut p = vec![0u8; PACKET_SIZE];
    p[..8].copy_from_slice(&[0x07, 0x03, 0x06, 0x02, 0x00, 0x00, 0x00, 0x00]);
    for (idx, c) in indices.iter().zip(rgb) {
        let off = 3 * (*idx as usize) + DATA_BYTE;
        p[off] = c.r;
        p[off + 1] = c.g;
        p[off + 2] = c.b;
    }
    p
}

#[derive(Default)]
pub struct A4Tech {
    active: bool,
    /// Layout indices for mice; empty for the B820R keyboard.
    mouse_indices: Vec<u8>,
}

impl Module for A4Tech {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "A4TechController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[Zone]>,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        for p in control_packets(GAIN_CONTROL) {
            hid.send_feature(&p)?;
        }
        self.active = true;
        if table::device(i).is_some_and(|d| d.protocol == "mouse") {
            // Mouse and mousemat: layout from upstream RGBController_BloodyMouse.
            let zones =
                mouse::layout(i.pid).ok_or_else(|| err("no Bloody mouse layout for this PID"))?;
            self.mouse_indices = mouse::led_indices(zones);
            let n = self.mouse_indices.len();
            return Ok(Capabilities {
                name: id.model.unwrap_or_else(|| "Bloody mouse".into()),
                kind: if i.pid == 0xfa60 {
                    DeviceKind::Mousemat
                } else {
                    DeviceKind::Mouse
                },
                layout: LedLayout {
                    width: n as u16,
                    height: 1,
                    leds: (0..n)
                        .map(|k| freergb_core::Led {
                            name: format!("LED {}", k + 1),
                            pos: (k as u16, 0),
                        })
                        .collect(),
                },
                firmware: None,
                restore: Restore::Firmware,
                zones: zones
                    .iter()
                    .map(|(name, idx)| Zone {
                        name: (*name).into(),
                        leds: idx.len(),
                    })
                    .collect(),
            });
        }
        self.mouse_indices.clear();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Bloody B820R".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: B820_KEYS as u16,
                height: 1,
                leds: (0..B820_KEYS)
                    .map(|n| freergb_core::Led {
                        name: format!("Key {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::Firmware,
            zones: vec![Zone {
                name: "Keys".into(),
                leds: B820_KEYS,
            }],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active {
            return Err(err("A4Tech module is not initialized"));
        }
        if !self.mouse_indices.is_empty() {
            if colors.len() != self.mouse_indices.len() {
                return Err(err(format!(
                    "Bloody mouse needs {} LED colours, got {}",
                    self.mouse_indices.len(),
                    colors.len()
                )));
            }
            hid.send_feature(&mouse_packet(&self.mouse_indices, colors))?;
            return Ok(());
        }
        if colors.len() != B820_KEYS {
            return Err(err(format!(
                "Bloody B820R needs {B820_KEYS} key colours, got {}",
                colors.len()
            )));
        }
        for p in direct_packets(colors) {
            hid.send_feature(&p)?;
        }
        Ok(())
    }

    /// Upstream destructor: `RELEASE_CONTROL` hands the keyboard back to its firmware.
    fn shutdown(&mut self, _: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.active {
            self.active = false;
            // Upstream mice have no release packet; only the B820R keyboard gets one.
            if self.mouse_indices.is_empty() {
                for p in control_packets(RELEASE_CONTROL) {
                    hid.send_feature(&p)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
