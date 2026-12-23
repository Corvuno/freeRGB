// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
/// (pid, protocol) pairs with a ported colour path. The K510 (0x619A) is left
/// out: it has stored effects only, which would be written to the keyboard.
pub const SUPPORTED: &[(u16, &str)] = &[
    (0xC963, "four-zone"),
    (0xC985, "four-zone"),
    (0xC984, "four-zone"),
    (0xC975, "four-zone"),
    (0xC973, "four-zone"),
    (0xC965, "four-zone"),
    (0xC955, "four-zone"),
    (0x60D5, "k500"),
    (0x60E4, "m300"),
    (0xC935, "legacy"),
    (0xC956, "legacy"),
    (0xC957, "legacy"),
    (0xC967, "legacy"),
    (0xC968, "legacy"),
    (0xC977, "gen7-8"),
    (0xC978, "gen7-8"),
    (0xC987, "gen7-8"),
    (0xC988, "gen7-8"),
    (0xC997, "gen7-8"),
    (0xC998, "gen7-8"),
    (0xC195, "gen7-8"),
    (0xC197, "gen7-8"),
];
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub protocol: &'static str,
    pub leds: usize,
}
#[derive(Debug)]
pub struct Device {
    pub vid: u16,
    pub pid: u16,
    pub protocol: &'static str,
    pub leds: usize,
}
/// `LENOVO_PAGE`, and the usage of the four-zone or the per-LED keyboards. The
/// ITE chips expose several interfaces under one product id.
fn right_interface(protocol: &str, i: &InterfaceInfo) -> bool {
    match protocol {
        "four-zone" => i.usage_page == 0xff89 && i.usage == 0xcc,
        "legacy" | "gen7-8" => i.usage_page == 0xff89 && i.usage == 0x07,
        "k500" => i.interface == 3,
        "m300" => i.usage_page == 0xff01 && i.usage == 0x01,
        _ => true,
    }
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = DETECTORS.iter().find(|d| d.vid == i.vid && d.pid == i.pid);
    match d {
        Some(d) if SUPPORTED.contains(&(d.pid, d.protocol)) && right_interface(d.protocol, i) => {
            Identification {
                supported: true,
                model: Some(d.name.into()),
                kind: Some(DeviceKind::Accessory),
                reason: None,
            }
        }
        Some(d) => Identification {
            supported: false,
            model: Some(d.name.into()),
            kind: Some(DeviceKind::Accessory),
            reason: Some(format!(
                "Lenovo {}: wrong interface, or its {} protocol has no colour path without saving",
                d.name, d.protocol
            )),
        },
        None => Identification {
            supported: false,
            model: None,
            kind: None,
            reason: Some("no Lenovo HID detector for this VID/PID".into()),
        },
    }
}
pub fn device(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| d.vid == i.vid && d.pid == i.pid)
}
/// The interface each detector asks for.
pub fn catalog_interface(d: &Detector) -> InterfaceInfo {
    let (usage_page, usage) = match d.protocol {
        "legacy" | "gen7-8" => (0xff89, 0x07),
        "m300" => (0xff01, 0x01),
        _ => (0xff89, 0xcc),
    };
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: if d.protocol == "k500" { 3 } else { 0 },
        usage_page,
        usage,
        product: None,
    }
}
