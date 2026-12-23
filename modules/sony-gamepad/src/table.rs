// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub dualsense: bool,
}

pub fn device(i: &InterfaceInfo) -> Option<&'static Detector> {
    crate::devices_table::DETECTORS
        .iter()
        .find(|d| d.vid == i.vid && d.pid == i.pid)
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = device(i);
    // DualShock 4 and DualSense light bars are ported. Both DualSense PIDs
    // share one detector upstream (the Edge is registered the same way).
    let supported = d.is_some();
    Identification {
        supported,
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::Accessory),
        reason: Some(if supported {
            "Sony light bar report (simulated only)".into()
        } else {
            "no Sony gamepad HID detector".into()
        }),
    }
}
