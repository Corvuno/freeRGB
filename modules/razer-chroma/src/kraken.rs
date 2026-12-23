// SPDX-License-Identifier: GPL-2.0-or-later
//! Kraken V3 and V4 headsets (`RazerKrakenV3Controller`,
//! `RazerKrakenV4Controller`). Both take plain output reports, Direct mode only.
use freergb_core::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kraken {
    V3,
    V4 {
        transaction_id: u8,
        wireless_flag: u8,
    },
}

impl Kraken {
    /// Kind of the detector function, `None` for other Razer controllers.
    pub fn of(function: &str, pid: u16, transaction_id: u8) -> Option<Kraken> {
        match function {
            "DetectRazerKrakenV3Controllers" => Some(Kraken::V3),
            "DetectRazerKrakenV4Controllers" => Some(Kraken::V4 {
                transaction_id,
                // the wireless Kraken V4 and Kitty V3 Pro
                wireless_flag: if matches!(pid, 0x056c | 0x0588) {
                    0x80
                } else {
                    0
                },
            }),
            _ => None,
        }
    }

    /// Colours one report can carry.
    pub fn max_leds(self) -> u32 {
        match self {
            Kraken::V3 => 4,
            Kraken::V4 { .. } => 15,
        }
    }

    /// Sent once before the first colours: V3 selects Direct mode and then
    /// sets the brightness (`DeviceUpdateMode`); V4 needs nothing.
    pub fn setup(self) -> Vec<Vec<u8>> {
        match self {
            Kraken::V3 => [
                [0x40, 0x01, 0x00, 0x0f, 0x08],
                [0x40, 0x02, 0x00, 0x00, 0xff],
            ]
            .iter()
            .map(|head| {
                let mut report = vec![0; 15];
                report[..head.len()].copy_from_slice(head);
                report
            })
            .collect(),
            Kraken::V4 { .. } => Vec::new(),
        }
    }

    /// `SetDirect`; `colors` holds at most [`Kraken::max_leds`] entries.
    pub fn colors(self, colors: &[Rgb]) -> Vec<u8> {
        let rgb = colors.iter().flat_map(|c| [c.r, c.g, c.b]);
        match self {
            Kraken::V3 => {
                let mut report = vec![0; 15];
                report[..2].copy_from_slice(&[0x40, 0x03]);
                for (byte, value) in report[3..].iter_mut().zip(rgb) {
                    *byte = value;
                }
                report
            }
            Kraken::V4 {
                transaction_id,
                wireless_flag,
            } => {
                let mut report = vec![0; 64];
                report[0] = 0x02;
                report[2] = transaction_id;
                report[6] = 5 + 3 * colors.len() as u8;
                report[7] = 0x0f;
                report[8] = 0x03;
                report[9] = wireless_flag;
                // arguments[4]: last column; the colours follow. Upstream
                // leaves the checksum of these reports at 0.
                report[14] = colors.len().saturating_sub(1) as u8;
                for (byte, value) in report[15..62].iter_mut().zip(rgb) {
                    *byte = value;
                }
                report
            }
        }
    }
}
