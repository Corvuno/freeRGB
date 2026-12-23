// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `DetectCoolerMasterMonitor` rows for the
//! GM27-FQS (0x01BB) and GM34-CWQ ARGB (0x01BF). Interface 0, usage page 0xFF00, usage 1.
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;
pub const INTERFACE: i32 = 0;
pub const PIDS: [u16; 2] = [0x01BB, 0x01BF];

pub fn model(pid: u16) -> Option<&'static str> {
    match pid {
        0x01BB => Some("Cooler Master GM27-FQS ARGB Monitor"),
        0x01BF => Some("Cooler Master GM34-CWQ ARGB Monitor"),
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
        kind: found.map(|_| DeviceKind::Other),
        reason: found
            .is_none()
            .then(|| "no Cooler Master ARGB monitor detector for this interface".into()),
    }
}
