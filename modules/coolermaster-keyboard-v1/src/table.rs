// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `DetectCoolerMasterV1Keyboards`
//! rows (interface 1, usage page 0xFF00, usage 1).
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;
pub const INTERFACE: i32 = 1;

pub fn model(pid: u16) -> Option<&'static str> {
    match pid {
        0x003C => Some("Cooler Master MasterKeys Pro S"),
        0x003B => Some("Cooler Master MasterKeys Pro L"),
        0x0047 => Some("Cooler Master MasterKeys Pro L White"),
        _ => None,
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let found = (i.vid == VID
        && i.interface == INTERFACE
        && i.usage_page == USAGE_PAGE
        && i.usage == USAGE)
        .then(|| model(i.pid))
        .flatten();
    Identification {
        supported: found.is_some(),
        model: found.map(|n| n.into()),
        kind: found.map(|_| DeviceKind::Keyboard),
        reason: found
            .is_none()
            .then(|| "no Cooler Master V1 keyboard detector for this interface".into()),
    }
}
