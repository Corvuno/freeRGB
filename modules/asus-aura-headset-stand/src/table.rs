// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

#[derive(Debug, Clone, PartialEq)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: u8,
    pub usage_page: u16,
    pub usage: u16,
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = device(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::HeadsetStand),
        reason: d
            .is_none()
            .then(|| "no ASUS Aura headset stand HID detector for this interface".into()),
    }
}

pub fn device(i: &InterfaceInfo) -> Option<&'static Detector> {
    // upstream: REGISTER_HID_DETECTOR_I, interface 0 only
    DETECTORS
        .iter()
        .find(|d| d.vid == i.vid && d.pid == i.pid && i.interface == 0)
}
