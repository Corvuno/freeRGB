// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
}
/// Everest (`MountainKeyboardController`). The Everest 60 uses another protocol
/// whose upstream files are GPL-2.0-only, so it stays unported.
pub const EVEREST_PID: u16 = 0x0001;

pub fn device(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && d.interface == i.interface
            && d.usage_page == i.usage_page
            && d.usage == i.usage
    })
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = device(i);
    let supported = d.is_some_and(|d| d.pid == EVEREST_PID);
    Identification {
        supported,
        model: d.map(|x| x.name.to_string()),
        kind: d.map(|_| DeviceKind::Keyboard),
        reason: match (d, supported) {
            (_, true) => None,
            (Some(_), false) => Some("Mountain Everest 60 protocol is not ported".into()),
            (None, _) => Some("no Mountain keyboard HID detector for this interface".into()),
        },
    }
}
