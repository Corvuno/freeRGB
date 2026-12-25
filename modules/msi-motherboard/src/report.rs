// SPDX-License-Identifier: GPL-2.0-or-later
//! Settings blocks and colour packets of the MSI Mystic Light controllers.
//!
//! The settings block (report 0x52) holds one record per zone and ends with the
//! save flag. Blocks sent by this module are the block read from the board with
//! only the records of driven zones changed; the save flag is always 0, so
//! nothing is written to the controller's flash.
//! Sources: MSIMotherboardCommon.h and the MSIMotherboard{112,162,185}Controller
//! classes (OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac).
use crate::table::{Board, Board185, Direct};
use freergb_core::Rgb;

pub const REPORT_ID: u8 = 0x52;
/// upstream: MSIMotherboardControllerDetect.cpp probe buffer size
pub const PROBE_LEN: usize = 200;
pub const FW_PACKET_LEN: usize = 64;
/// upstream: sizeof(FeaturePacket_PerLED_185)
pub const PER_LED_LEN: usize = 5 + 240 * 3;

const JRGB1: u8 = 1;
const JRGB2: u8 = 2;
const PIPE1: u8 = 3;
const PIPE2: u8 = 4;
const JRAINBOW1: u8 = 8;
const JRAINBOW2: u8 = 9;
const JRAINBOW3: u8 = 10;
const JCORSAIR: u8 = 11;
const ONBOARD: u8 = 13;

const MODE_STATIC: u8 = 1;
/// Highest value of upstream's MSI_MODE that a board can report.
const MODE_MAX: u8 = 39;
const BRIGHTNESS_100: u8 = 10 << 2;
const CUSTOM_COLOR: u8 = 0x80;
const SYNC_ONBOARD: u8 = 0x01;

/// upstream: SYNC_PER_LED_MODE_JRAINBOW_LED_COUNT / _CORSAIR_LED_COUNT
const JRAINBOW_LEDS: usize = 40;
const JCORSAIR_LEDS: usize = 120;

/// One zone shown to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneSpec {
    pub zone: u8,
    pub leds: usize,
}

impl ZoneSpec {
    pub fn name(&self) -> &'static str {
        match self.zone {
            JRGB1 => "JRGB1",
            JRGB2 => "JRGB2",
            PIPE1 => "PIPE1",
            PIPE2 => "PIPE2",
            JRAINBOW1 => "JRAINBOW1",
            JRAINBOW2 => "JRAINBOW2",
            JRAINBOW3 => "JRAINBOW3",
            JCORSAIR => "JCORSAIR",
            _ => "Onboard LEDs",
        }
    }
}

impl Board {
    pub fn block_len(&self) -> usize {
        match self {
            Board::Bytes112 => 112,
            Board::Bytes162(_) => 162,
            Board::Bytes185(_) => 185,
        }
    }

    pub fn zones(&self) -> Vec<ZoneSpec> {
        let spec = |zone, leds| ZoneSpec { zone, leds };
        let all = match self {
            // The block has records for six onboard LEDs; upstream lists a
            // seventh one whose colour it drops.
            Board::Bytes112 => vec![
                spec(JRGB1, 1),
                spec(JRAINBOW1, 1),
                spec(JCORSAIR, 1),
                spec(ONBOARD, 6),
            ],
            Board::Bytes162(b) => b
                .zones
                .iter()
                .map(|&z| spec(z, if z == ONBOARD { b.onboard } else { 1 }))
                .collect(),
            Board::Bytes185(b) => b
                .zones
                .iter()
                // In zone based mode upstream writes colour values
                // over the fan count of the Corsair record. That header is left alone.
                .filter(|&&z| b.direct == Direct::PerLed || z != JCORSAIR)
                .map(|&z| {
                    let per_led = b.direct == Direct::PerLed;
                    let leds = match z {
                        ONBOARD => b.onboard,
                        PIPE1 => b.pipe1,
                        PIPE2 => b.pipe2,
                        JRAINBOW1 | JRAINBOW2 if per_led => JRAINBOW_LEDS,
                        JRAINBOW3 | JCORSAIR if per_led => JCORSAIR_LEDS,
                        _ => 1,
                    };
                    spec(z, leds)
                })
                .collect(),
        };
        all.into_iter().filter(|z| z.leds > 0).collect()
    }

    /// Offset of a zone record in the settings block (upstream: GetZoneData()).
    /// `ONBOARD` is the master record, `ONBOARD + n` onboard LED n.
    fn record(&self, zone: u8) -> Option<usize> {
        let onboard = usize::from(zone.saturating_sub(ONBOARD));
        match self {
            Board::Bytes112 | Board::Bytes162(_) => match zone {
                JRGB1 => Some(1),
                JRAINBOW1 => Some(11),
                JCORSAIR => Some(21),
                ONBOARD..=19 => Some(41 + onboard * 10),
                20..=23 if self.block_len() == 162 => Some(41 + onboard * 10),
                JRAINBOW2 if self.block_len() == 162 => Some(141),
                JRGB2 if self.block_len() == 162 => Some(151),
                _ => None,
            },
            Board::Bytes185(b) => {
                let mixed = b.pid >= 0x7D03;
                match zone {
                    JRGB1 => Some(1),
                    PIPE1 => Some(11),
                    PIPE2 => Some(21),
                    JRAINBOW1 => Some(31),
                    JRAINBOW2 => Some(42),
                    JRAINBOW3 | JCORSAIR => Some(53),
                    19 if mixed => Some(64),
                    ONBOARD..=22 => Some(74 + onboard * 10),
                    JRGB2 if mixed => Some(134),
                    JRGB2 => Some(174),
                    _ => None,
                }
            }
        }
    }

    /// Checks the settings read from the board before anything is sent.
    pub fn check_settings(&self, block: &[u8]) -> Result<(), String> {
        let len = self.block_len();
        // upstream accepts one extra byte, which some HID backends count.
        if block.len() != len && block.len() != len + 1 {
            return Err(format!(
                "the board answered with {} bytes instead of {len}",
                block.len()
            ));
        }
        if block[0] != REPORT_ID {
            return Err(format!("unexpected report {:#04x}", block[0]));
        }
        if block[len - 1] != 0 {
            return Err("the save flag of the settings is set".into());
        }
        let records = self.zones().into_iter().map(|z| z.zone).chain([ONBOARD]);
        for at in records.filter_map(|z| self.record(z)) {
            let brightness = (block[at + 4] >> 2) & 0x1F;
            if block[at] > MODE_MAX || brightness > 10 {
                return Err(format!(
                    "unknown settings at byte {at}: mode {}, brightness {brightness}",
                    block[at]
                ));
            }
        }
        Ok(())
    }

    /// The settings block for one frame: `settings` with new colours.
    pub fn colour_block(&self, settings: &[u8], colors: &[Rgb]) -> Vec<u8> {
        let mut block = settings[..self.block_len()].to_vec();
        *block.last_mut().unwrap() = 0;
        let zone_based = matches!(self, Board::Bytes185(_));
        let mut write = |zone: u8, c: Rgb| {
            let Some(at) = self.record(zone) else { return };
            // upstream 112/162: SetMode(STATIC) keeps the sync bits of a record
            // except the onboard one; the master record starts as custom colour
            // only. upstream 185: records hold custom colour only.
            let flags = if zone_based || zone == ONBOARD {
                CUSTOM_COLOR
            } else if zone < ONBOARD {
                (block[at + 8] | CUSTOM_COLOR) & !SYNC_ONBOARD
            } else {
                block[at + 8] | CUSTOM_COLOR
            };
            block[at..at + 10].copy_from_slice(&[
                MODE_STATIC,
                c.r,
                c.g,
                c.b,
                BRIGHTNESS_100,
                c.r,
                c.g,
                c.b,
                flags,
                0,
            ]);
        };
        if zone_based {
            // Without this record the onboard LEDs keep following its effect.
            write(ONBOARD, Rgb::default());
        }
        let mut rest = colors;
        for spec in self.zones() {
            let (zone_colors, tail) = rest.split_at(spec.leds);
            rest = tail;
            if spec.zone != ONBOARD {
                write(spec.zone, zone_colors[0]);
                continue;
            }
            if !zone_based {
                write(ONBOARD, zone_colors[0]);
            }
            for (led, &c) in zone_colors.iter().enumerate() {
                write(ONBOARD + 1 + led as u8, c);
            }
        }
        block
    }
}

/// upstream: `enable_per_led_msg` in synchronized mode. Switches a 185-byte
/// board to per-LED colours until other settings are sent or power is lost.
pub const ENABLE_PER_LED: [u8; 185] = {
    let mut p = [0u8; 185];
    p[0] = REPORT_ID;
    // (offset, speed and brightness, colour flags) of the 10-byte records
    let records: [(usize, u8, u8); 17] = [
        (1, 0x08, 0x80),
        (11, 0x2A, 0x80),
        (21, 0x2A, 0x80),
        (31, 0x29, 0x80),
        (42, 0x29, 0x80),
        (64, 0x28, 0x80),
        (74, 0xA9, 0xBF),
        (84, 0x28, 0x80),
        (94, 0x28, 0x80),
        (104, 0x28, 0x80),
        (114, 0x28, 0x80),
        (124, 0x28, 0x80),
        (134, 0x28, 0x80),
        (144, 0x28, 0x80),
        (154, 0x28, 0x80),
        (164, 0x28, 0x80),
        (174, 0x2A, 0x80),
    ];
    let mut i = 0;
    while i < records.len() {
        let (at, speed, flags) = records[i];
        p[at] = MODE_STATIC;
        p[at + 4] = speed;
        p[at + 8] = flags;
        i += 1;
    }
    p[74] = 0x25; // MSI_DIRECT_MODE on the onboard master record
    p[41] = JRAINBOW_LEDS as u8;
    p[52] = JRAINBOW_LEDS as u8;
    // Corsair record: effect, fan flags, padding[2], LED count
    p[53] = MODE_STATIC;
    p[57] = 0x29;
    p[61] = 0x82;
    p[63] = JCORSAIR_LEDS as u8;
    p
};

/// upstream: `per_led_data_onboard_and_sync`, all zones in one report.
pub fn per_led_packet(board: &Board185, zones: &[ZoneSpec], colors: &[Rgb]) -> Vec<u8> {
    let mut p = vec![0u8; PER_LED_LEN];
    p[..5].copy_from_slice(&[0x53, 0x25, 0x06, 0x00, 0x00]);
    let pipe1 = board.onboard;
    let pipe2 = pipe1 + board.pipe1;
    let jrgb = pipe2 + board.pipe2;
    let jrainbow1 = jrgb + board.jrgbs;
    let jrainbow2 = jrainbow1 + JRAINBOW_LEDS;
    let jcorsair = jrainbow2 + JRAINBOW_LEDS;
    let mut rest = colors;
    for spec in zones {
        let (zone_colors, tail) = rest.split_at(spec.leds);
        rest = tail;
        let start = match spec.zone {
            PIPE1 => pipe1,
            PIPE2 => pipe2,
            JRGB1 => jrgb,
            JRGB2 => jrgb + 1,
            JRAINBOW1 => jrainbow1,
            JRAINBOW2 => jrainbow2,
            JRAINBOW3 | JCORSAIR => jcorsair,
            _ => 0,
        };
        for (led, c) in zone_colors.iter().enumerate() {
            let at = 5 + (start + led) * 3;
            p[at..at + 3].copy_from_slice(&[c.r, c.g, c.b]);
        }
    }
    p
}

/// upstream: ReadFwVersion() request; 0xB0 asks for APROM, 0xB6 for LDROM.
pub fn fw_request(command: u8) -> Vec<u8> {
    let mut p = vec![0xCC; FW_PACKET_LEN];
    p[0] = 0x01;
    p[1] = command;
    p
}
