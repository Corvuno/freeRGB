// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `DetectCoolerMasterGD160` row (PID 0x01A9).
//! Interface 0, usage page 0xFF00, usage 1.
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const PID: u16 = 0x01A9;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;
pub const INTERFACE: i32 = 0;

pub fn identify(i: &InterfaceInfo) -> Identification {
    let found = i.vid == VID
        && i.pid == PID
        && i.interface == INTERFACE
        && i.usage_page == USAGE_PAGE
        && i.usage == USAGE;
    Identification {
        supported: found,
        model: found.then(|| "Cooler Master GD160 ARGB Gaming Desk".into()),
        kind: found.then_some(DeviceKind::Other),
        reason: (!found).then(|| "not the GD160 detector interface".into()),
    }
}
