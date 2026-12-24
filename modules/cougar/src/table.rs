// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream's detector registrations for this family.
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    /// -1 where upstream does not filter on the interface number.
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
}

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "Cougar 700K EVO Gaming Keyboard",
        vid: 0x060b,
        pid: 0x7010,
        interface: 3,
        usage_page: 0xff00,
        usage: 0x0001,
    },
    Detector {
        name: "Cougar Revenger ST",
        vid: 0x12cf,
        pid: 0x0412,
        interface: 0,
        usage_page: 0x0001,
        usage: 0x0002,
    },
];

pub fn find(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && (d.interface < 0 || d.interface == i.interface)
            && d.usage_page == i.usage_page
            && d.usage == i.usage
    })
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = find(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|d| d.name.into()),
        kind: d.map(|d| kind(d.pid)),
        reason: d
            .is_none()
            .then(|| "not a supported interface of this keyboard or mouse".into()),
    }
}

pub fn kind(pid: u16) -> DeviceKind {
    if pid == 0x0412 {
        DeviceKind::Mouse
    } else {
        DeviceKind::Keyboard
    }
}
