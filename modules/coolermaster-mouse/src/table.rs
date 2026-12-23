// SPDX-License-Identifier: GPL-2.0-or-later
//! Upstream `CoolerMasterControllerDetect.cpp` at bbc77470: `REGISTER_HID_DETECTOR_IPU` rows for
//! `DetectCoolerMasterMouse` and `DetectCoolerMasterMouse711` (interface 1, usage page 0xFF00, usage 1).
//! MM531 (0x0097) is commented out upstream.
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x2516;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const USAGE: u16 = 1;
pub const INTERFACE: i32 = 1;

/// How the three colour bytes are placed. Upstream `CMMMController` constructor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    /// MM530: buttons at mode/speed/NFI_1, wheel at red/green/blue, logo at NFI_2/NFI_3/brightness.
    Mm530,
    /// MM720 and MM730 (the 7xx branch): buttons at red/green/blue, wheel at mode/speed/NFI_1, logo as MM530.
    Mm7xx,
    /// MM711 (upstream `CMMM711Controller`): wheel at mode/speed/NFI_1, logo at NFI_2/NFI_3/brightness, no buttons.
    Mm711,
}

pub fn model(pid: u16) -> Option<(&'static str, Model)> {
    match pid {
        0x0065 => Some(("Cooler Master MM530", Model::Mm530)),
        0x0141 => Some(("Cooler Master MM720", Model::Mm7xx)),
        0x0165 => Some(("Cooler Master MM730", Model::Mm7xx)),
        0x0101 => Some(("Cooler Master MM711", Model::Mm711)),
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
        model: found.map(|(n, _)| n.into()),
        kind: found.map(|_| DeviceKind::Mouse),
        reason: found
            .is_none()
            .then(|| "no Cooler Master mouse detector for this interface".into()),
    }
}
