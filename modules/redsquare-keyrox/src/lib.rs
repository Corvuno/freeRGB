// SPDX-License-Identifier: GPL-2.0-or-later
// Red Square Keyrox TKL keyboards, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "redsquare-keyrox";
pub const KIND: &str = "keyboard";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "Red Square Keyrox TKL",
        vid: 0x1a2c,
        pid: 0x1511,
        interface: Some(3),
        usage_page: Some(0xff00),
        usage: Some(0x02),
    },
    Detector {
        name: "Red Square Keyrox TKL V2",
        vid: 0x1a2c,
        pid: 0x2511,
        interface: Some(3),
        usage_page: Some(0xff00),
        usage: Some(0x02),
    },
];

pub fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && d.interface.is_none_or(|v| v == i.interface)
            && d.usage_page.is_none_or(|v| v == i.usage_page)
            && d.usage.is_none_or(|v| v == i.usage)
    })
}

fn protocol(text: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, text)
}

#[derive(Default)]
pub struct RedsquareKeyrox {
    ready: bool,
}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Keyboard,
        layout: LedLayout {
            width: width.max(1) as u16,
            height: count.div_ceil(width.max(1)).max(1) as u16,
            leds: (0..count)
                .map(|n| Led {
                    name: format!("LED {}", n + 1),
                    pos: ((n % width.max(1)) as u16, (n / width.max(1)) as u16),
                })
                .collect(),
        },
        firmware: None,
        restore: Restore::LastFrame,
        zones: zones
            .iter()
            .map(|(name, leds)| Zone {
                name: (*name).into(),
                leds: *leds,
            })
            .collect(),
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|d| d.name.into()),
        kind: d.map(|_| DeviceKind::Keyboard),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
const SEQUENCE: [usize; 87] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 70, 51, 52, 53,
    58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 50, 75, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86,
    88, 89, 94, 95, 96, 98, 100, 101, 102, 103, 104, 105, 106,
];
const POSITIONS: [(u16, u16); 87] = [
    (0, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (11, 0),
    (12, 0),
    (13, 0),
    (14, 0),
    (15, 0),
    (16, 0),
    (17, 0),
    (0, 1),
    (1, 1),
    (2, 1),
    (3, 1),
    (4, 1),
    (5, 1),
    (6, 1),
    (7, 1),
    (8, 1),
    (9, 1),
    (10, 1),
    (11, 1),
    (12, 1),
    (13, 1),
    (15, 1),
    (16, 1),
    (17, 1),
    (0, 2),
    (2, 2),
    (3, 2),
    (4, 2),
    (5, 2),
    (6, 2),
    (7, 2),
    (8, 2),
    (9, 2),
    (10, 2),
    (11, 2),
    (12, 2),
    (13, 2),
    (14, 2),
    (15, 2),
    (16, 2),
    (17, 2),
    (0, 3),
    (2, 3),
    (3, 3),
    (4, 3),
    (5, 3),
    (6, 3),
    (7, 3),
    (8, 3),
    (9, 3),
    (10, 3),
    (11, 3),
    (12, 3),
    (14, 3),
    (0, 4),
    (2, 4),
    (3, 4),
    (4, 4),
    (5, 4),
    (6, 4),
    (7, 4),
    (8, 4),
    (9, 4),
    (10, 4),
    (11, 4),
    (13, 4),
    (16, 4),
    (0, 5),
    (1, 5),
    (2, 5),
    (6, 5),
    (10, 5),
    (11, 5),
    (13, 5),
    (14, 5),
    (15, 5),
    (16, 5),
    (17, 5),
];

/// Custom-mode colours: (R, G, B, brightness) at each key's slot.
fn frame_report(colors: &[Rgb]) -> [u8; 521] {
    let mut r = [0u8; 521];
    r[5..8].copy_from_slice(&[0xb0, 0x01, 0x07]);
    for (slot, c) in SEQUENCE.iter().zip(colors) {
        let at = 9 + slot * 4;
        r[at..at + 4].copy_from_slice(&[c.r, c.g, c.b, 0xff]);
    }
    r
}

impl Module for RedsquareKeyrox {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: MODULE_ID.into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        let mut select = [0u8; 521];
        select[5] = 0x01;
        select[7] = 0x04;
        select[9] = 0x0c;
        hid.send_feature(&select)?;
        hid.delay_ms(10)?;
        self.ready = true;
        let mut c = capabilities(d.name, 18, &[("Keyboard", POSITIONS.len())]);
        c.layout.height = 6;
        for (led, pos) in c.layout.leds.iter_mut().zip(POSITIONS) {
            led.pos = pos;
        }
        Ok(c)
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != SEQUENCE.len() {
            return Err(protocol("wrong number of colours"));
        }
        hid.send_feature(&frame_report(colors))?;
        hid.delay_ms(10)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
