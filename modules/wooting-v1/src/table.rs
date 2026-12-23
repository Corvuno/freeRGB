// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::{LEGACY, OLD_VID, USAGE_PAGE_V1};
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

/// Model name for a legacy V1 PID on VID 03EB and usage page 0x1337, if upstream registers it.
pub fn model(pid: u16) -> Option<&'static str> {
    LEGACY.iter().find(|(p, _)| *p == pid).map(|(_, n)| *n)
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let name = (i.vid == OLD_VID && i.usage_page == USAGE_PAGE_V1)
        .then(|| model(i.pid))
        .flatten();
    Identification {
        supported: name.is_some(),
        model: name.map(|n| n.into()),
        kind: name.map(|_| DeviceKind::Keyboard),
        reason: name
            .is_none()
            .then(|| "no Wooting V1 HID detector for this device".into()),
    }
}
