// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub const VID: u16 = 0x1E7D;
/// Roccat Burst Core, one LED (upstream `ROCCAT_BURST_CORE_PID`).
pub const PID_CORE: u16 = 0x2DE6;
/// Roccat Burst Pro, two LEDs (upstream `ROCCAT_BURST_PRO_PID`).
pub const PID_PRO: u16 = 0x2DE1;
pub const USAGE_PAGE: u16 = 0xFF01;
pub const USAGE: u16 = 0x0001;

/// Returns the model name and LED count for a supported detector row.
pub fn model(i: &InterfaceInfo) -> Option<(&'static str, usize)> {
    if i.vid != VID || i.usage_page != USAGE_PAGE || i.usage != USAGE || i.interface != 3 {
        return None;
    }
    match i.pid {
        PID_CORE => Some(("Roccat Burst Core", 1)),
        PID_PRO => Some(("Roccat Burst Pro", 2)),
        _ => None,
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let m = model(i);
    Identification {
        supported: m.is_some(),
        model: m.map(|(name, _)| name.into()),
        kind: m.map(|_| DeviceKind::Mouse),
        reason: m
            .is_none()
            .then(|| "no Roccat Burst detector for this interface".into()),
    }
}
