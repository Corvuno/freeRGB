// SPDX-License-Identifier: GPL-2.0-or-later
//! Alienware AW3225QF monitor lighting, ported from OpenRGB
//! `AlienwareMonitorController` at bbc77470a7cba56af60989e54ba910d5ac66a3ac.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "alienware-monitor";
pub const VID: u16 = 0x187C;
pub const PID: u16 = 0x1013;
pub const REPORT_LEN: usize = 65;
/// Upstream sleeps 50 ms after every report.
const DELAY_MS: u64 = 50;
/// LED names and ids, upstream `SetupZones`.
const LEDS: [(&str, u8); 3] = [("Logo", 0x01), ("Number", 0x02), ("Power Button", 0x08)];
/// Target that sets all three LEDs at once.
const ALL: u8 = 0x0B;

pub fn device_list() -> serde_json::Value {
    serde_json::json!([{"name":"Alienware AW3225QF","vid":VID,"pid":PID,"kind":"accessory","interface":null,"usage_page":null}])
}

/// `AlienwareMonitorController::SendColor` with `fillInChecksum`.
pub fn color_report(led: u8, c: Rgb) -> [u8; REPORT_LEN] {
    let mut p = [0xFF; REPORT_LEN];
    p[..14].copy_from_slice(&[
        0x00, 0x92, 0x37, 0x0A, 0x00, 0x51, 0x87, 0xD0, 0x04, led, c.r, c.g, c.b, 0x64,
    ]);
    p[14] = p[5..=13].iter().fold(110, |sum, &b| sum ^ b);
    p
}

/// The three reports of `AlienwareMonitorController::Initialize`.
pub fn init_reports() -> [[u8; REPORT_LEN]; 3] {
    let mut first = [0xFF; REPORT_LEN];
    first[..5].copy_from_slice(&[0x00, 0x95, 0x00, 0x00, 0x00]);
    let mut second = [0xFF; REPORT_LEN];
    second[..13].copy_from_slice(&[
        0x00, 0x92, 0x37, 0x08, 0x00, 0x51, 0x85, 0x01, 0xFE, 0x03, 0x00, 0x06, 0x40,
    ]);
    let mut third = [0x00; REPORT_LEN];
    third[..4].copy_from_slice(&[0x00, 0x93, 0x37, 0x12]);
    [first, second, third]
}

fn send(hid: &mut dyn Hid, report: &[u8]) -> Result<(), ModuleError> {
    hid.write(report)?;
    match hid.delay_ms(DELAY_MS) {
        Err(e) if e.code == ErrorCode::Unsupported => Ok(()),
        other => other,
    }
}

#[derive(Default)]
pub struct Device {
    active: bool,
    sent: Option<[Rgb; 3]>,
}

impl Module for Device {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AlienwareMonitorController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        // Upstream registers no interface or usage filter; only the vendor
        // usage page named in its detector file is accepted here.
        let supported = i.vid == VID && i.pid == PID && matches!(i.usage_page, 0 | 0xFFDA);
        Identification {
            supported,
            model: supported.then(|| "Alienware AW3225QF".into()),
            kind: supported.then_some(DeviceKind::Accessory),
            reason: (!supported).then(|| "not the Alienware AW3225QF lighting interface".into()),
        }
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = self.identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        for report in init_reports() {
            send(hid, &report)?;
        }
        self.active = true;
        self.sent = None;
        Ok(Capabilities {
            name: "Alienware AW3225QF".into(),
            kind: DeviceKind::Accessory,
            layout: LedLayout {
                width: 3,
                height: 1,
                leds: LEDS
                    .iter()
                    .enumerate()
                    .map(|(n, (name, _))| Led {
                        name: (*name).into(),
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
        })
    }
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let colors: [Rgb; 3] = match colors.try_into() {
            Ok(c) if self.active => c,
            _ => {
                return Err(ModuleError::new(
                    ErrorCode::Protocol,
                    "invalid Alienware monitor frame",
                ))
            }
        };
        // The host sends a frame on every tick; unchanged colours are not
        // repeated, as upstream only writes on a change.
        if self.sent == Some(colors) {
            return Ok(());
        }
        self.sent = None;
        if colors[0] == colors[1] && colors[1] == colors[2] {
            send(hid, &color_report(ALL, colors[0]))?;
        } else {
            for ((_, led), color) in LEDS.iter().zip(colors) {
                send(hid, &color_report(*led, color))?;
            }
        }
        self.sent = Some(colors);
        Ok(())
    }
    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
