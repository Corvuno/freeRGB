// SPDX-License-Identifier: GPL-2.0-or-later
//! Sony DualShock 4 light bar, ported from OpenRGB `SonyDS4Controller` at
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac. DualSense stays unsupported.
pub mod devices_table;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "sony-gamepad";

/// CRC-32 as used by CRCPP `CRC_32()`: reflected, poly 0xEDB88320, init and xorout 0xFFFFFFFF.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// USB light-bar report (`sendReportUSB`).
pub fn usb_report(r: u8, g: u8, b: u8) -> Vec<u8> {
    vec![0x05, 0x07, 0x00, 0x00, 0x00, 0x00, r, g, b, 0x00, 0x00]
}

/// Bluetooth light-bar report (`sendReportBT`): built as 79 bytes, the leading
/// 0xA2 removed (hidapi adds it), and CRC-32 of the first 75 bytes appended.
pub fn bt_report(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut buf = [0u8; 79];
    buf[..12].copy_from_slice(&[
        0xa2, 0x11, 0xC0, 0x00, 0x07, 0x00, 0x00, 0x00, 0x00, r, g, b,
    ]);
    let crc = crc32(&buf[..75]);
    let mut out = buf[1..].to_vec();
    out[74..78].copy_from_slice(&crc.to_le_bytes());
    out
}

/// DualSense Direct mode (`SONY_DUALSENSE_DIRECT_MODE_VALUE`).
pub const DS_DIRECT_MODE: u8 = 0x01;
/// `SONY_DUALSENSE_DEFAULT_BRIGHTNESS`, sent as `0x02 - brightness`.
pub const DS_DEFAULT_BRIGHTNESS: u8 = 0x01;
/// Lightbar plus five player LEDs.
pub const DS_LEDS: usize = 6;

/// Player-LED byte: 0x20 plus one bit per player LED (colours 1..5) that is not black.
fn player_bits(colors: &[Rgb]) -> u8 {
    colors[1..DS_LEDS]
        .iter()
        .enumerate()
        .fold(0x20u8, |acc, (k, c)| {
            acc | (u8::from(c.r | c.g | c.b != 0) << k)
        })
}

/// DualSense output report (`SonyDualSenseController::SetColors`). `colors[0]`
/// is the lightbar and `colors[1..6]` are the player LEDs.
pub fn dualsense_report(colors: &[Rgb], bluetooth: bool) -> Vec<u8> {
    let c0 = colors[0];
    let bright = 0x02 - DS_DEFAULT_BRIGHTNESS;
    let bits = player_bits(colors);
    if bluetooth {
        let mut buf = [0u8; 79];
        buf[..5].copy_from_slice(&[0xa2, 0x31, 0x02, 0x0F, 0x55]);
        buf[11] = DS_DIRECT_MODE;
        buf[41] = 0xFF;
        buf[44] = 0x02;
        buf[45] = bright;
        buf[46] = bits;
        buf[47] = c0.r;
        buf[48] = c0.g;
        buf[49] = c0.b;
        let crc = crc32(&buf[..75]);
        let mut out = buf[1..].to_vec();
        out[74..78].copy_from_slice(&crc.to_le_bytes());
        out
    } else {
        let mut b = vec![0u8; 48];
        b[0] = 0x02;
        b[1] = 0x0F;
        b[2] = 0x55;
        b[9] = DS_DIRECT_MODE;
        b[39] = 0xFF;
        b[43] = bright;
        b[44] = bits;
        b[45] = c0.r;
        b[46] = c0.g;
        b[47] = c0.b;
        b
    }
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

#[derive(Default)]
pub struct SonyGamepad {
    active: bool,
    bluetooth: bool,
    dualsense: bool,
}

impl Module for SonyGamepad {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "SonyGamepadController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    /// Upstream constructor: request feature report 0x02, then look for a
    /// Bluetooth input report (ID 0x11) among the next five reads.
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        if table::device(i).is_some_and(|d| d.dualsense) {
            // Upstream DualSense: Bluetooth is `interface_number == -1`, no reads.
            self.dualsense = true;
            self.bluetooth = i.interface == -1;
            self.active = true;
            let leds: Vec<Led> = (0..DS_LEDS)
                .map(|n| Led {
                    name: if n == 0 {
                        "Lightbar".into()
                    } else {
                        format!("Player {n}")
                    },
                    pos: (n as u16, 0),
                })
                .collect();
            return Ok(Capabilities {
                name: id.model.unwrap_or_else(|| "Sony DualSense".into()),
                kind: DeviceKind::Accessory,
                layout: LedLayout {
                    width: DS_LEDS as u16,
                    height: 1,
                    leds,
                },
                firmware: None,
                restore: Restore::LastFrame,
                zones: vec![
                    Zone {
                        name: "Lightbar".into(),
                        leds: 1,
                    },
                    Zone {
                        name: "Player LEDs".into(),
                        leds: 5,
                    },
                ],
            });
        }
        self.dualsense = false;
        let _ = hid.get_feature(&[0x02], 64);
        self.bluetooth = false;
        for _ in 0..5 {
            if let Ok(buf) = hid.read(64, -1) {
                if buf.first() == Some(&0x11) {
                    self.bluetooth = true;
                    break;
                }
            }
        }
        self.active = true;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Sony DualShock 4".into()),
            kind: DeviceKind::Accessory,
            layout: LedLayout {
                width: 1,
                height: 1,
                leds: vec![Led {
                    name: "Light bar".into(),
                    pos: (0, 0),
                }],
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Light bar".into(),
                leds: 1,
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active {
            return Err(err("Sony DualShock 4 module is not initialized"));
        }
        if self.dualsense {
            if colors.len() != DS_LEDS {
                return Err(err(
                    "DualSense needs six colours: lightbar and five player LEDs",
                ));
            }
            hid.write(&dualsense_report(colors, self.bluetooth))?;
            return Ok(());
        }
        let [c] = colors else {
            return Err(err("DualShock 4 needs exactly one light bar colour"));
        };
        let report = if self.bluetooth {
            bt_report(c.r, c.g, c.b)
        } else {
            usb_report(c.r, c.g, c.b)
        };
        hid.write(&report)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        // Upstream destructor only closes the device; no restore report.
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
