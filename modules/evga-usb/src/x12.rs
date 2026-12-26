// SPDX-License-Identifier: GPL-2.0-or-later
//! EVGA X12 mouse, ported from OpenRGB `EVGAX12Controller`: static colours
//! with a read-back, then the static mode once.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{Capabilities, DeviceKind, ErrorCode, ModuleError, Restore, Zone};

pub const PID: u16 = 0x2422;
/// LED names and firmware slots; slot 1 has no LED.
pub const LEDS: [(&str, usize); 3] = [("Side", 0), ("Scroll Wheel", 2), ("Logo", 3)];
const REPORT_LEN: usize = 40;
const DELAY_MS: u64 = 5;
const ATTEMPTS: usize = 3;
const READ_ATTEMPTS: usize = 5;

fn pause(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    match hid.delay_ms(DELAY_MS) {
        Err(e) if e.code == ErrorCode::Unsupported => Ok(()),
        other => other,
    }
}

/// Header of a get (direction 1) or set (direction 2) report.
fn report(direction: u8, command: u8) -> [u8; REPORT_LEN] {
    let mut p = [0; REPORT_LEN];
    p[..4].copy_from_slice(&[0x07, 0xEA, direction, command]);
    p
}

/// `SetStaticReport`: brightness and colour per slot, full brightness.
pub fn static_report(colors: &[Rgb]) -> [u8; REPORT_LEN] {
    let mut p = report(2, 2);
    // Every slot starts with the profile.
    p[20..24].fill(1);
    for (&(_, slot), c) in LEDS.iter().zip(colors) {
        p[4 + slot * 4..8 + slot * 4].copy_from_slice(&[255, c.r, c.g, c.b]);
    }
    p
}

/// `SetModeReport(EVGA_X12_MODE_STATIC)`
pub fn static_mode() -> [u8; REPORT_LEN] {
    let mut p = report(2, 1);
    for (_, slot) in LEDS {
        p[4 + slot] = 1;
    }
    p
}

/// `GetReport` for the stored static colours.
fn read_static(hid: &mut dyn Hid) -> Result<Option<Vec<u8>>, ModuleError> {
    hid.send_feature(&report(1, 2))?;
    for _ in 0..READ_ATTEMPTS {
        pause(hid)?;
        let reply = hid.get_feature(&[0x07], REPORT_LEN)?;
        if reply.len() == REPORT_LEN && reply[1] == 0xEA && reply[3] == 2 {
            return Ok(Some(reply));
        }
    }
    Ok(None)
}

#[derive(Default)]
pub struct State {
    activated: bool,
    sent: Option<[u8; REPORT_LEN]>,
}

impl State {
    pub fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let wanted = static_report(colors);
        // The host sends a frame on every tick; only changes are written.
        if self.sent == Some(wanted) {
            return Ok(());
        }
        self.sent = None;
        let mut confirmed = false;
        for _ in 0..ATTEMPTS {
            hid.send_feature(&wanted)?;
            pause(hid)?;
            if read_static(hid)?.is_some_and(|r| r[4..20] == wanted[4..20]) {
                confirmed = true;
                break;
            }
        }
        if !confirmed {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "the EVGA X12 did not take the colours",
            ));
        }
        if !self.activated {
            pause(hid)?;
            hid.send_feature(&static_mode())?;
            self.activated = true;
        }
        self.sent = Some(wanted);
        Ok(())
    }
}

pub fn capabilities(name: String) -> Capabilities {
    Capabilities {
        name,
        kind: DeviceKind::Mouse,
        layout: LedLayout {
            width: 3,
            height: 1,
            leds: LEDS
                .iter()
                .enumerate()
                .map(|(n, (name, _))| Led {
                    name: format!("{name} LED"),
                    pos: (n as u16, 0),
                })
                .collect(),
        },
        firmware: None,
        restore: Restore::LastFrame,
        zones: LEDS
            .iter()
            .map(|(name, _)| Zone {
                name: (*name).into(),
                leds: 1,
            })
            .collect(),
    }
}
