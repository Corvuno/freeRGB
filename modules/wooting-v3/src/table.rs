// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::{BASES, NEW_VID, USAGE_PAGE_V3};
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

/// Model name for a USB PID on the new VID and usage page 0xFF55, if it is one of the upstream rows.
pub fn model(pid: u16) -> Option<&'static str> {
    let base = pid & !0x3;
    BASES
        .iter()
        .find(|(b, _)| *b == base)
        .map(|(_, n)| *n)
        .filter(|_| pid & 0x3 <= 2)
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let name = (i.vid == NEW_VID && i.usage_page == USAGE_PAGE_V3)
        .then(|| model(i.pid))
        .flatten();
    Identification {
        supported: name.is_some(),
        model: name.map(|n| n.into()),
        kind: name.map(|_| DeviceKind::Keyboard),
        reason: name
            .is_none()
            .then(|| "no Wooting V3 HID detector for this device".into()),
    }
}
