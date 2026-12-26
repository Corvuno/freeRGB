// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: u8,
    pub usage_page: u16,
    pub usage: u16,
    /// "keyboard", "mouse", "wireless" (receiver) or "x12".
    pub protocol: &'static str,
}
fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && i32::from(d.interface) == i.interface
            && d.usage_page == i.usage_page
            && d.usage == i.usage
    })
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    let supported = d.is_some_and(|d| matches!(d.protocol, "keyboard" | "x12"));
    Identification {
        supported,
        model: d.map(|x| x.name.into()),
        kind: d.map(|d| {
            if d.protocol == "keyboard" {
                DeviceKind::Keyboard
            } else {
                DeviceKind::Mouse
            }
        }),
        reason: (!supported).then(|| {
            if d.is_some() {
                "the EVGA X20 saves every change to the mouse".into()
            } else {
                "no EVGA HID detector for this interface".into()
            }
        }),
    }
}
