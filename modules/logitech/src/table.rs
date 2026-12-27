// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use crate::g502x;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
}
/// Handlers whose Direct-mode path is fully ported to Rust and audited
/// against the upstream OpenRGB controllers. Everything else stays
/// inventoried but unsupported.
pub const SUPPORTED_HANDLERS: &[&str] = &[
    "DetectLogitechKeyboardG213",
    "DetectLogitechKeyboardG815",
    "DetectLogitechKeyboardG915",
    "DetectLogitechKeyboardG915Receiver2",
    "DetectLogitechKeyboardG915Wired",
    "DetectLogitechMouseG203L",
    "DetectLogitechMouseG600",
    "DetectLogitechG933",
    "DetectLogitechX56",
];
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = DETECTORS.iter().find(|d| d.vid == i.vid && d.pid == i.pid);
    match d {
        Some(d) if !crate::keyboards::interface_matches(d.handler, i) => Identification {
            supported: false,
            model: Some(d.name.into()),
            kind: Some(DeviceKind::Accessory),
            reason: Some("not the lighting interface of this keyboard".into()),
        },
        Some(d) if SUPPORTED_HANDLERS.contains(&d.handler) => Identification {
            supported: true,
            model: Some(d.name.into()),
            kind: Some(DeviceKind::Accessory),
            reason: None,
        },
        Some(d) => Identification {
            supported: false,
            model: Some(d.name.into()),
            kind: Some(DeviceKind::Accessory),
            reason: Some(format!(
                "Logitech detector {} is inventoried but its direct-mode protocol path is not fully ported (audit)",
                d.handler
            )),
        },
        None if g502x::table::device(i).is_some() => g502x::table::identify(i),
        None => Identification {
            supported: false,
            model: None,
            kind: None,
            reason: Some("no Logitech HID detector for this VID/PID".into()),
        },
    }
}
pub fn handler(i: &InterfaceInfo) -> Option<&'static str> {
    DETECTORS
        .iter()
        .find(|d| d.vid == i.vid && d.pid == i.pid)
        .map(|d| d.handler)
}

/// The devices for the signed list. A device whose lighting interface is known is listed
/// with it: its other interfaces are no devices of their own, and the virtual keyboard of
/// G HUB has the ids of a G813 but not that interface.
pub fn listed() -> Vec<serde_json::Value> {
    let mut devices: Vec<_> = DETECTORS
        .iter()
        .filter(|d| SUPPORTED_HANDLERS.contains(&d.handler))
        .map(|d| {
            let name = if g502x::table::shares_receiver(d.vid, d.pid) {
                "Logitech G915 or G502 X PLUS (Lightspeed receiver)"
            } else {
                d.name
            };
            let mut device = serde_json::json!({
                "name": name, "kind": "accessory", "vid": d.vid, "pid": d.pid,
            });
            if let Some(at) = crate::keyboards::lighting_interface(d.handler) {
                device["interface"] = at.0.into();
                device["usage_page"] = at.1.into();
                device["usage"] = at.2.into();
            }
            device
        })
        .collect();
    // The receiver's row also serves the wireless G502 X PLUS; the cable is new.
    let cables = g502x::table::DETECTORS.iter().filter(|d| !d.receiver);
    devices.extend(cables.map(|d| {
        serde_json::json!({
            "name": d.name, "kind": "mouse", "vid": d.vid, "pid": d.pid,
            "usage_page": d.usage_page, "usage": d.usage,
        })
    }));
    devices
}
