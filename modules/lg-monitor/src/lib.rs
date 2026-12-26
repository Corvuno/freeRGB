// SPDX-License-Identifier: GPL-2.0-or-later
// LG UltraGear monitor lighting, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, colour only, no save command is sent; upstream
// notes that the device may store settings itself.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "lg-monitor";
pub const KIND: &str = "accessory";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[Detector {
    name: "LG 27GN950-B Monitor",
    vid: 0x043e,
    pid: 0x9a8a,
    interface: Some(1),
    usage_page: Some(0xff01),
    usage: Some(0x01),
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
pub struct LgMonitor {
    direct: bool,
}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Accessory,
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
        kind: d.map(|_| DeviceKind::Accessory),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
fn xor(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |a, b| a ^ b)
}

/// Report ID 0, "SC", the body, XOR checksum, "ED".
fn command(body: &[u8]) -> [u8; 65] {
    let mut r = [0u8; 65];
    r[1..3].copy_from_slice(b"SC");
    r[3..3 + body.len()].copy_from_slice(body);
    let end = 3 + body.len();
    r[end] = xor(&r[1..end]);
    r[end + 1..end + 3].copy_from_slice(b"ED");
    r
}

/// The 192-byte colour message, split into three reports.
fn frame_reports(colors: &[Rgb]) -> [[u8; 65]; 3] {
    let mut data = [0u8; 192];
    data[..6].copy_from_slice(&[0x53, 0x43, 0xc1, 0x02, 0x91, 0x00]);
    for (n, c) in colors.iter().enumerate() {
        data[6 + n * 3..9 + n * 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    data[150] = xor(&data[..150]);
    data[151..153].copy_from_slice(b"ED");
    let mut out = [[0u8; 65]; 3];
    for (report, chunk) in out.iter_mut().zip(data.chunks(64)) {
        report[1..].copy_from_slice(chunk);
    }
    out
}

impl Module for LgMonitor {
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
        Ok(capabilities(d.name, 48, &[("Screen", 48)]))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if colors.len() != 48 {
            return Err(protocol("wrong number of colours"));
        }
        if !self.direct {
            hid.write(&command(&[0xcf, 0x02, 0x02, 0x01, 0x00]))?;
            hid.write(&command(&[0xca, 0x02, 0x02, 0x03, 0x08]))?;
            self.direct = true;
        }
        for report in frame_reports(colors) {
            hid.write(&report)?;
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
