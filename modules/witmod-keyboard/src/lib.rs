// SPDX-License-Identifier: GPL-2.0-or-later
// Witmod GK8110 and GK8120 keyboards, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, colour only, no save command is sent; upstream
// notes that the device may store settings itself.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "witmod-keyboard";
pub const KIND: &str = "keyboard";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[Detector {
    name: "Witmod Keyboard",
    vid: 0x0416,
    pid: 0xc345,
    interface: Some(2),
    usage_page: None,
    usage: None,
}];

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
pub struct WitmodKeyboard {
    /// Colours of the last frame that was sent completely.
    last: Vec<Rgb>,
    full: bool,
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
/// (buffer offset, column, row), from OpenRGB's KeyboardLayoutManager.
const TKL: [(usize, u16, u16); 87] = [
    (7, 0, 0),
    (13, 2, 0),
    (16, 3, 0),
    (19, 4, 0),
    (22, 5, 0),
    (28, 6, 0),
    (31, 7, 0),
    (34, 8, 0),
    (37, 9, 0),
    (40, 10, 0),
    (43, 11, 0),
    (46, 12, 0),
    (49, 13, 0),
    (52, 14, 0),
    (55, 15, 0),
    (58, 16, 0),
    (83, 0, 1),
    (86, 1, 1),
    (89, 2, 1),
    (92, 3, 1),
    (95, 4, 1),
    (98, 5, 1),
    (101, 6, 1),
    (104, 7, 1),
    (107, 8, 1),
    (110, 9, 1),
    (113, 10, 1),
    (116, 11, 1),
    (119, 12, 1),
    (135, 13, 1),
    (138, 14, 1),
    (141, 15, 1),
    (144, 16, 1),
    (159, 0, 2),
    (162, 1, 2),
    (165, 2, 2),
    (168, 3, 2),
    (171, 4, 2),
    (174, 5, 2),
    (177, 6, 2),
    (180, 7, 2),
    (183, 8, 2),
    (186, 9, 2),
    (199, 10, 2),
    (202, 11, 2),
    (205, 12, 2),
    (211, 13, 2),
    (214, 14, 2),
    (217, 15, 2),
    (220, 16, 2),
    (235, 0, 3),
    (241, 1, 3),
    (244, 2, 3),
    (247, 3, 3),
    (250, 4, 3),
    (263, 5, 3),
    (266, 6, 3),
    (269, 7, 3),
    (272, 8, 3),
    (275, 9, 3),
    (278, 10, 3),
    (281, 11, 3),
    (287, 13, 3),
    (311, 0, 4),
    (327, 2, 4),
    (330, 3, 4),
    (333, 4, 4),
    (336, 5, 4),
    (339, 6, 4),
    (342, 7, 4),
    (345, 8, 4),
    (348, 9, 4),
    (351, 10, 4),
    (354, 11, 4),
    (363, 13, 4),
    (369, 15, 4),
    (397, 0, 5),
    (400, 1, 5),
    (403, 2, 5),
    (415, 6, 5),
    (427, 10, 5),
    (430, 11, 5),
    (433, 12, 5),
    (436, 13, 5),
    (442, 14, 5),
    (455, 15, 5),
    (458, 16, 5),
];
/// (buffer offset, column, row), from OpenRGB's KeyboardLayoutManager.
const FULL: [(usize, u16, u16); 104] = [
    (7, 0, 0),
    (13, 2, 0),
    (16, 3, 0),
    (19, 4, 0),
    (22, 5, 0),
    (28, 6, 0),
    (31, 7, 0),
    (34, 8, 0),
    (37, 9, 0),
    (40, 10, 0),
    (43, 11, 0),
    (46, 12, 0),
    (49, 13, 0),
    (52, 14, 0),
    (55, 15, 0),
    (58, 16, 0),
    (83, 0, 1),
    (86, 1, 1),
    (89, 2, 1),
    (92, 3, 1),
    (95, 4, 1),
    (98, 5, 1),
    (101, 6, 1),
    (104, 7, 1),
    (107, 8, 1),
    (110, 9, 1),
    (113, 10, 1),
    (116, 11, 1),
    (119, 12, 1),
    (135, 13, 1),
    (138, 14, 1),
    (141, 15, 1),
    (144, 16, 1),
    (147, 17, 1),
    (150, 18, 1),
    (153, 19, 1),
    (156, 20, 1),
    (159, 0, 2),
    (162, 1, 2),
    (165, 2, 2),
    (168, 3, 2),
    (171, 4, 2),
    (174, 5, 2),
    (177, 6, 2),
    (180, 7, 2),
    (183, 8, 2),
    (186, 9, 2),
    (199, 10, 2),
    (202, 11, 2),
    (205, 12, 2),
    (211, 13, 2),
    (214, 14, 2),
    (217, 15, 2),
    (220, 16, 2),
    (223, 17, 2),
    (226, 18, 2),
    (229, 19, 2),
    (232, 20, 2),
    (235, 0, 3),
    (241, 1, 3),
    (244, 2, 3),
    (247, 3, 3),
    (250, 4, 3),
    (263, 5, 3),
    (266, 6, 3),
    (269, 7, 3),
    (272, 8, 3),
    (275, 9, 3),
    (278, 10, 3),
    (281, 11, 3),
    (287, 13, 3),
    (299, 17, 3),
    (302, 18, 3),
    (305, 19, 3),
    (311, 0, 4),
    (327, 2, 4),
    (330, 3, 4),
    (333, 4, 4),
    (336, 5, 4),
    (339, 6, 4),
    (342, 7, 4),
    (345, 8, 4),
    (348, 9, 4),
    (351, 10, 4),
    (354, 11, 4),
    (363, 13, 4),
    (369, 15, 4),
    (375, 17, 4),
    (378, 18, 4),
    (391, 19, 4),
    (394, 20, 4),
    (397, 0, 5),
    (400, 1, 5),
    (403, 2, 5),
    (415, 6, 5),
    (427, 10, 5),
    (430, 11, 5),
    (433, 12, 5),
    (436, 13, 5),
    (442, 14, 5),
    (455, 15, 5),
    (458, 16, 5),
    (461, 18, 5),
    (467, 19, 5),
];

fn keys(full: bool) -> &'static [(usize, u16, u16)] {
    if full {
        &FULL
    } else {
        &TKL
    }
}

/// Eight packets over a 512-byte buffer; the first six bytes of each block are
/// replaced by the header, as upstream does.
fn frame_reports(keys: &[(usize, u16, u16)], colors: &[Rgb]) -> [[u8; 64]; 8] {
    let mut buffer = [0u8; 512];
    for (key, c) in keys.iter().zip(colors) {
        buffer[key.0 - 1..key.0 + 2].copy_from_slice(&[c.r, c.g, c.b]);
    }
    let mut out = [[0u8; 64]; 8];
    for (i, packet) in out.iter_mut().enumerate() {
        packet.copy_from_slice(&buffer[64 * i..64 * (i + 1)]);
        let size = if i == 7 { 0x12 } else { 0x36 };
        packet[..6].copy_from_slice(&[0x01, 0x0f, 0, 0, i as u8, size]);
    }
    out
}

impl Module for WitmodKeyboard {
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
        let mut ask = [0u8; 64];
        ask[..2].copy_from_slice(&[0x01, 0x0d]);
        hid.write(&ask)?;
        // Unanswered or unknown models use the 87-key layout, as upstream does.
        self.full = false;
        for _ in 0..10 {
            let reply = hid.read(64, 150)?;
            if reply.len() > 2 && reply[..2] == [0x01, 0x0d] && reply[2..].iter().any(|b| *b != 0) {
                self.full = reply.windows(6).any(|w| w == b"GK8120");
                break;
            }
        }
        // Custom (per-key) mode at full brightness.
        let mut mode = [0u8; 64];
        mode[..2].copy_from_slice(&[0x01, 0x07]);
        mode[6] = 0x0a;
        mode[7] = 0x04;
        hid.write(&mode)?;
        hid.delay_ms(10)?;
        self.ready = true;
        let keys = keys(self.full);
        let width = if self.full { 21 } else { 17 };
        let mut c = capabilities(d.name, width, &[("Keyboard", keys.len())]);
        c.layout.height = 6;
        for (led, key) in c.layout.leds.iter_mut().zip(keys) {
            led.pos = (key.1, key.2);
        }
        Ok(c)
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.ready || colors.len() != keys(self.full).len() {
            return Err(protocol("wrong number of colours"));
        }
        // The keyboard may store what it receives, so an unchanged frame is not sent again.
        if colors == self.last {
            return Ok(());
        }
        for report in frame_reports(keys(self.full), colors) {
            hid.write(&report)?;
        }
        hid.delay_ms(10)?;
        self.last = colors.to_vec();
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
