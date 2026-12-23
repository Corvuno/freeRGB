// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `REGISTER_HID_DETECTOR_PU` rows for
//! `DetectCoolerMasterMousemats` (usage page 0xFF00, usage 1, any interface).
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;

pub fn model(pid: u16) -> Option<&'static str> {
    match pid {
        0x0105 => Some("Cooler Master MP750 Medium"),
        0x0107 => Some("Cooler Master MP750 Large"),
        0x0109 => Some("Cooler Master MP750 XL"),
        _ => None,
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let found = (i.vid == VID && i.usage_page == USAGE_PAGE && i.usage == USAGE)
        .then(|| model(i.pid))
        .flatten();
    Identification {
        supported: found.is_some(),
        model: found.map(|n| n.into()),
        kind: found.map(|_| DeviceKind::Mousemat),
        reason: found
            .is_none()
            .then(|| "no Cooler Master MP750 detector for this interface".into()),
    }
}
