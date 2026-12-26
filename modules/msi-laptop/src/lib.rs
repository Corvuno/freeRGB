// SPDX-License-Identifier: GPL-2.0-or-later
// MSI laptop keyboard and lightbar, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "msi-laptop";
pub const KIND: &str = "laptop";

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
        name: "MSI Laptop Keyboard",
        vid: 0x1038,
        pid: 0x1122,
        interface: None,
        usage_page: None,
        usage: None,
    },
    Detector {
        name: "MSI Laptop Lightbar",
        vid: 0x1038,
        pid: 0x1161,
        interface: Some(0),
        usage_page: None,
        usage: None,
    },
    Detector {
        name: "MSI GE68HX Keyboard",
        vid: 0x1038,
        pid: 0x113a,
        interface: Some(0),
        usage_page: None,
        usage: None,
    },
    Detector {
        name: "MSI GE68HX Lightbar",
        vid: 0x1038,
        pid: 0x114b,
        interface: Some(0),
        usage_page: None,
        usage: None,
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
pub struct MsiLaptop {
    pid: u16,
}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Laptop,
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
        kind: d.map(|_| DeviceKind::Laptop),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
const KEYBOARD: [u8; 102] = [
    4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28,
    29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 41, 43, 44, 45, 46, 47, 48, 51, 52, 53, 54, 55, 56,
    57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 73, 75, 76, 78, 79, 80, 81, 82, 83,
    84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 102, 224, 225, 226, 227, 228,
    240, 40, 42, 49, 100, 229, 230,
];
const LIGHTBAR_A18: [u8; 4] = [0, 1, 2, 3];
const LIGHTBAR_GE68: [u8; 53] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52,
];
const POSITIONS: [(u16, u16); 102] = [
    (1, 3),
    (5, 4),
    (3, 4),
    (3, 3),
    (3, 2),
    (4, 3),
    (5, 3),
    (6, 3),
    (8, 2),
    (7, 3),
    (8, 3),
    (9, 3),
    (7, 4),
    (6, 4),
    (9, 2),
    (10, 2),
    (1, 2),
    (4, 2),
    (2, 3),
    (5, 2),
    (7, 2),
    (4, 4),
    (2, 2),
    (2, 4),
    (6, 2),
    (1, 4),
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
    (0, 0),
    (0, 2),
    (6, 5),
    (11, 1),
    (12, 1),
    (11, 2),
    (12, 2),
    (10, 3),
    (11, 3),
    (0, 1),
    (8, 4),
    (9, 4),
    (10, 4),
    (0, 3),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (12, 0),
    (13, 0),
    (14, 0),
    (15, 0),
    (16, 0),
    (17, 0),
    (15, 1),
    (16, 1),
    (15, 2),
    (16, 2),
    (16, 5),
    (14, 5),
    (15, 5),
    (16, 4),
    (18, 1),
    (19, 1),
    (20, 1),
    (21, 1),
    (21, 2),
    (21, 4),
    (18, 4),
    (19, 4),
    (20, 4),
    (18, 3),
    (19, 3),
    (20, 3),
    (18, 2),
    (19, 2),
    (20, 2),
    (18, 5),
    (20, 5),
    (22, 0),
    (0, 5),
    (0, 4),
    (2, 5),
    (1, 5),
    (11, 5),
    (12, 5),
    (12, 3),
    (13, 1),
    (13, 2),
    (22, 5),
    (11, 4),
    (10, 5),
];

fn ids(pid: u16) -> &'static [u8] {
    match pid {
        0x1161 => &LIGHTBAR_A18,
        0x114b => &LIGHTBAR_GE68,
        _ => &KEYBOARD,
    }
}

/// 525-byte feature report: (id, R, G, B) entries, unused ids are 0xFF.
fn colour_report(kind: u8, ids: &[u8], colors: &[Rgb]) -> [u8; 525] {
    let mut r = [0u8; 525];
    r[1] = 0x0c;
    r[3] = kind;
    for entry in r[5..].as_chunks_mut::<4>().0 {
        entry[0] = 0xff;
    }
    for (entry, (id, c)) in r[5..]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(ids.iter().zip(colors))
    {
        entry.copy_from_slice(&[*id, c.r, c.g, c.b]);
    }
    r
}

/// Up to 30 twelve-byte entries: colour, six zeros, enable, zero, zone id.
fn lightbar_report(ids: &[u8], colors: &[Rgb]) -> [u8; 525] {
    let mut r = [0u8; 525];
    r[1] = 0x0e;
    r[3] = ids.len() as u8;
    for (entry, (id, c)) in r[5..]
        .as_chunks_mut::<12>()
        .0
        .iter_mut()
        .zip(ids.iter().zip(colors))
    {
        entry.copy_from_slice(&[c.r, c.g, c.b, 0, 0, 0, 0, 0, 0, 1, 0, *id]);
    }
    r
}

impl Module for MsiLaptop {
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
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        self.pid = i.pid;
        let n = ids(i.pid).len();
        Ok(match i.pid {
            0x1161 => capabilities(d.name, n, &[("Lightbar", n - 1), ("Logo", 1)]),
            0x114b => capabilities(d.name, n, &[("Logo", 1), ("Lightbar", n - 1)]),
            _ => {
                let mut c = capabilities(d.name, 23, &[("Keyboard", n)]);
                c.layout.height = 6;
                for (led, pos) in c.layout.leds.iter_mut().zip(POSITIONS) {
                    led.pos = pos;
                }
                c
            }
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.pid == 0 || colors.len() != ids(self.pid).len() {
            return Err(protocol("wrong number of colours"));
        }
        let leds = ids(self.pid);
        if self.pid != 0x114b {
            let kind = if self.pid == 0x1161 { 0x06 } else { 0x66 };
            hid.send_feature(&colour_report(kind, leds, colors))?;
            return Ok(());
        }
        for (ids, colors) in leds.chunks(30).zip(colors.chunks(30)) {
            hid.send_feature(&lightbar_report(ids, colors))?;
        }
        let mut commit = [0u8; 65];
        commit[1] = 0x0d;
        commit[3] = 0x02;
        hid.write(&commit)?;
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
