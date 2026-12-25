// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::probe::Hid as ProbeHid;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use report::ZoneSpec;
use table::{Board, Direct, COMMON_VID};

pub const MODULE_ID: &str = "msi-motherboard";
/// Longest wait for a firmware version answer.
const FW_TIMEOUT_MS: i32 = 1000;

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

struct Active {
    board: Board,
    zones: Vec<ZoneSpec>,
    leds: usize,
    /// The settings the board had before the first write.
    settings: Vec<u8>,
    per_led_enabled: bool,
    /// Last settings block the board accepted for colours. Empty before the first
    /// one and after a failed one, when the board's state is unknown.
    sent: Vec<u8>,
    /// Something was sent, so shutdown has to put `settings` back.
    changed: bool,
}

#[derive(Default)]
pub struct MsiMotherboard {
    /// Real product ID of a board with the common ID, from its serial number.
    common_pid: Option<u16>,
    active: Option<Active>,
}

/// upstream: the first four characters of the serial number are the product ID
/// in hexadecimal.
fn pid_from_serial(serial: &str) -> Option<u16> {
    let digits = serial.get(..4)?;
    digits
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| u16::from_str_radix(digits, 16).ok())?
}

fn firmware(hid: &mut dyn Hid, command: u8) -> Result<u8, ModuleError> {
    hid.write(&report::fw_request(command))?;
    let answer = hid.read(report::FW_PACKET_LEN, FW_TIMEOUT_MS)?;
    answer
        .get(2)
        .copied()
        .ok_or_else(|| err("the board did not report its firmware version"))
}

impl Module for MsiMotherboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "MSIMotherboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn probe(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn ProbeHid,
    ) -> Result<Identification, ModuleError> {
        let mut id = table::identify(i);
        if !id.supported || i.vid != COMMON_VID {
            return Ok(id);
        }
        self.common_pid = pid_from_serial(&hid.serial_string()?.unwrap_or_default());
        let refused = match self.common_pid {
            Some(pid) => table::board(pid).err(),
            None => Some("the serial number holds no product ID"),
        };
        id.supported = refused.is_none();
        id.reason = refused.map(Into::into);
        Ok(id)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.active = None;
        let id = table::identify(i);
        if !id.supported {
            return Err(err(id.reason.unwrap_or_else(|| "unsupported".into())));
        }
        let pid = if i.vid == COMMON_VID {
            self.common_pid
                .ok_or_else(|| err("the product ID was not verified by the probe"))?
        } else {
            i.pid
        };
        let board = table::board(pid).map_err(err)?;

        // The length of the answer is the protocol version. Nothing is sent to a
        // board that does not answer with the layout known for its product ID.
        let probe = hid.get_feature(&[report::REPORT_ID], report::PROBE_LEN)?;
        board.check_settings(&probe).map_err(err)?;
        let aprom = firmware(hid, 0xB0)?;
        let ldrom = firmware(hid, 0xB6)?;
        if let Board::Bytes185(b) = board {
            if aprom < b.min_firmware {
                return Err(err("the controller firmware is too old for direct colours"));
            }
        }
        let mut settings = hid.get_feature(&[report::REPORT_ID], board.block_len())?;
        board.check_settings(&settings).map_err(err)?;
        settings.truncate(board.block_len());

        let zones = board.zones();
        let names: Vec<String> = zones
            .iter()
            .flat_map(|z| {
                (1..=z.leds).map(move |n| match z.leds {
                    1 => format!("{} LED", z.name()),
                    _ => format!("{} LED {n}", z.name()),
                })
            })
            .collect();
        let version = |v: u8| format!("{}.{}", v >> 4, v & 0x0F);
        let capabilities = Capabilities {
            name: id.model.unwrap_or_else(|| "MSI Mystic Light".into()),
            kind: DeviceKind::LightingController,
            layout: LedLayout {
                width: names.len() as u16,
                height: 1,
                leds: names
                    .into_iter()
                    .enumerate()
                    .map(|(n, name)| Led {
                        name,
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: Some(format!(
                "APROM: {}, LDROM: {}",
                version(aprom),
                version(ldrom)
            )),
            restore: Restore::Firmware,
            zones: zones
                .iter()
                .map(|z| Zone {
                    name: z.name().into(),
                    leds: z.leds,
                })
                .collect(),
        };
        self.active = Some(Active {
            board,
            leds: capabilities.layout.leds.len(),
            zones,
            settings,
            per_led_enabled: false,
            sent: Vec::new(),
            changed: false,
        });
        Ok(capabilities)
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let a = self
            .active
            .as_mut()
            .ok_or_else(|| err("MSI module is not initialized"))?;
        if colors.len() != a.leds {
            return Err(err("invalid MSI frame"));
        }
        a.changed = true;
        match a.board {
            Board::Bytes185(b) if b.direct == Direct::PerLed => {
                if !a.per_led_enabled {
                    hid.send_feature(&report::ENABLE_PER_LED)?;
                    a.per_led_enabled = true;
                }
                hid.send_feature(&report::per_led_packet(b, &a.zones, colors))?;
            }
            board => {
                // These boards take colours as part of their settings, so an
                // unchanged picture is not sent again.
                let block = board.colour_block(&a.settings, colors);
                if a.sent != block {
                    a.sent.clear();
                    hid.send_feature(&block)?;
                    a.sent = block;
                }
            }
        }
        Ok(())
    }

    /// Puts the settings back that were read before the first write.
    fn shutdown(&mut self, _: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(a) = self.active.take().filter(|a| a.changed) else {
            return Ok(());
        };
        hid.send_feature(&a.settings)?;
        if let Board::Bytes185(_) = a.board {
            // upstream: a mode change on these boards takes two reports, as MSI's
            // own software sends them.
            hid.send_feature(&a.settings)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
