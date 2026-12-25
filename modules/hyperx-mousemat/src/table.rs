// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: u8,
    /// 0 means any usage page / usage (upstream registers none for it).
    pub usage_page: u16,
    pub usage: u16,
    /// LED count from upstream detect: zones 15 + 5, or 2 for the Pulsefire XL.
    pub leds: usize,
}

pub fn find(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && i32::from(d.interface) == i.interface
            && (d.usage_page == 0 || (d.usage_page == i.usage_page && d.usage == i.usage))
    })
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = find(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::Mousemat),
        reason: if d.is_some() {
            None
        } else {
            Some("no HyperX mousemat HID detector for this interface".into())
        },
    }
}
