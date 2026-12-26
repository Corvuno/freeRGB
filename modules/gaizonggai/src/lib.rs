// SPDX-License-Identifier: GPL-2.0-or-later
//! GaiZhongGai HID module. Colour packets are ported from OpenRGB
//! `GaiZhongGaiKeyboardController::SendColors` at bbc77470a7cba56af60989e54ba910d5ac66a3ac.
//! Only temporary colour control is used; flash and channel-length writes are never sent.
pub mod devices_table;
pub mod table;

use freergb_core::{LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "gaizonggai";
const REPORT_LEN: usize = 65;
const PACKET_DATA: usize = 63;
const DELAY_MS: u64 = 2;

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// Builds the report list upstream sends for one frame. `grb` is the colour
/// data in upstream order: G, R, B per LED.
pub fn packets(pid: u16, grb: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, ModuleError> {
    let chunk = |cmd: u8, start: usize, len: usize| (cmd, grb[start..start + len].to_vec());
    Ok(match pid {
        // 68 PRO: 63 + 63 + 63 + 15 bytes, the last report is zero padded.
        0x4700 => vec![
            chunk(0x10, 0, PACKET_DATA),
            chunk(0x11, 63, PACKET_DATA),
            chunk(0x12, 126, PACKET_DATA),
            chunk(0x13, 189, 15),
        ],
        // 42 PRO: 126 bytes in two full reports.
        0x4701 => vec![chunk(0x10, 0, PACKET_DATA), chunk(0x11, 63, PACKET_DATA)],
        // 17+Touch PRO and 20 PRO: 60 bytes at offset 204 (68 LEDs in).
        0x4770 | 0x4772 => vec![chunk(0x10, 204, 60)],
        // 17 PRO: 51 bytes at offset 204.
        0x4771 => vec![chunk(0x10, 204, 51)],
        // Dial: its four LEDs start at byte 255 (85 LEDs in). Upstream copies
        // 63 bytes there, 51 of them past the end of its colour data; those
        // are sent as zeros.
        0x4720 => vec![chunk(0x10, 255, 12)],
        _ => return Err(err("GaiZhongGai PID has no direct packet layout")),
    })
}

fn report(cmd: u8, data: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; REPORT_LEN];
    r[1] = cmd;
    r[2..2 + data.len()].copy_from_slice(data);
    r
}

fn pause(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    match hid.delay_ms(DELAY_MS) {
        Err(e) if e.code == ErrorCode::Unsupported => Ok(()),
        other => other,
    }
}

#[derive(Default)]
pub struct GaiZhongGai {
    pid: u16,
    leds: usize,
    active: bool,
}

impl Module for GaiZhongGai {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "GaiZongGaiKeyboardController".into(),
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
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        let leds = match (id.supported, table::direct_leds(i.pid)) {
            (true, Some(n)) => n,
            _ => {
                return Err(ModuleError::new(
                    ErrorCode::Unsupported,
                    id.reason.unwrap_or_else(|| "unsupported".into()),
                ))
            }
        };
        // The Dial's table count (89) includes 85 slots it does not have.
        let leds = if i.pid == 0x4720 { 4 } else { leds };
        self.pid = i.pid;
        self.leds = leds;
        self.active = true;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "GaiZhongGai".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: leds as u16,
                height: 1,
                leds: (0..leds)
                    .map(|n| freergb_core::Led {
                        name: format!("LED {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::Firmware,
            zones: vec![Zone {
                name: "Keys".into(),
                leds,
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
            return Err(err("GaiZhongGai module is not initialized"));
        }
        if colors.len() != self.leds {
            return Err(err(format!(
                "GaiZhongGai needs {} LED colours, got {}",
                self.leds,
                colors.len()
            )));
        }
        let mut grb = Vec::with_capacity(267);
        if self.pid == 0x4720 {
            grb.resize(255, 0);
        }
        for c in colors {
            grb.extend_from_slice(&[c.g, c.r, c.b]);
        }
        let reports = packets(self.pid, &grb)?;
        let last = reports.len() - 1;
        for (n, (cmd, data)) in reports.iter().enumerate() {
            hid.write(&report(*cmd, data))?;
            if n != last {
                pause(hid)?;
            }
        }
        Ok(())
    }

    /// Upstream destructor: asks the controller to return to its built-in effect.
    fn shutdown(&mut self, _: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.active {
            self.active = false;
            hid.write(&report(0xFF, &[]))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
