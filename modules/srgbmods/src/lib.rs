// SPDX-License-Identifier: GPL-2.0-or-later
// SRGBmods LED controllers, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, direct colour only, nothing is saved.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "srgbmods";
pub const KIND: &str = "lighting_controller";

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
        name: "SRGBmods Pico LED Controller",
        vid: 0x16d0,
        pid: 0x1123,
        interface: None,
        usage_page: None,
        usage: None,
    },
    Detector {
        name: "SRGBmods LED Controller v1",
        vid: 0x16d0,
        pid: 0x1205,
        interface: None,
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
pub struct Srgbmods {
    pico: bool,
    zones: Vec<usize>,
}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::LightingController,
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
        kind: d.map(|_| DeviceKind::LightingController),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
const DEFAULT_LEDS: usize = 120;

fn packet(header: [u8; 4], colors: &[Rgb]) -> [u8; 65] {
    let mut r = [0u8; 65];
    r[1..5].copy_from_slice(&header);
    for (n, c) in colors.iter().enumerate() {
        r[5 + n * 3..8 + n * 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    r
}

impl Module for Srgbmods {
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
        self.initialize_with_zones(i, None, hid)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        zones: Option<&[Zone]>,
        _: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        self.pico = d.pid == 0x1123;
        let (headers, max) = if self.pico { (2, 512) } else { (1, 800) };
        self.zones = (0..headers)
            .map(|n| {
                zones
                    .and_then(|z| z.get(n))
                    .map_or(DEFAULT_LEDS, |z| z.leds)
                    .min(max)
            })
            .collect();
        let names = ["Addressable RGB Header 1", "Addressable RGB Header 2"];
        let list: Vec<_> = names.into_iter().zip(self.zones.iter().copied()).collect();
        Ok(capabilities(d.name, DEFAULT_LEDS, &list))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.zones.is_empty() || colors.len() != self.zones.iter().sum::<usize>() {
            return Err(protocol("wrong number of colours"));
        }
        let mut rest = colors;
        for (channel, &count) in self.zones.iter().enumerate() {
            let (zone, tail) = rest.split_at(count);
            rest = tail;
            let total = count.div_ceil(20) as u8;
            for (n, chunk) in zone.chunks(20).enumerate() {
                let header = if self.pico {
                    [n as u8 + 1, 0, total, channel as u8 + 1]
                } else {
                    [n as u8 + 1, total, 0, 0xaa]
                };
                hid.write(&packet(header, chunk))?;
            }
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
