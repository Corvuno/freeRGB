// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `DetectCoolerMasterV2Keyboards` rows for the
//! eight devices ported here (interface 1, usage page 0xFF00, usage 1).
//! Left out on purpose: CK530, CK530 V2, CK550 V2, MK730, SK630 and SK650. Their upstream Initialize
//! selects a saved profile (`SetActiveProfile`), which this module does not send. See PROVENANCE.md.
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;
pub const INTERFACE: i32 = 1;
pub const PIDS: [u16; 8] = [
    0x0067, 0x007F, 0x0157, 0x0159, 0x0149, 0x014B, 0x015D, 0x01AB,
];

pub fn model(pid: u16) -> Option<&'static str> {
    match pid {
        0x0067 => Some("Cooler Master MK750"),
        0x007F => Some("Cooler Master CK552"),
        0x0157 => Some("Cooler Master SK620 Black"),
        0x0159 => Some("Cooler Master SK620 White"),
        0x0149 => Some("Cooler Master SK622 Black"),
        0x014B => Some("Cooler Master SK622 White"),
        0x015D => Some("Cooler Master SK652"),
        0x01AB => Some("Cooler Master SK653"),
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
            .then(|| "no Cooler Master V2 keyboard detector for this interface".into()),
    }
}
