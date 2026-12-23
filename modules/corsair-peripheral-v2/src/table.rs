// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    /// 255 = any interface; 65535 = any usage page (upstream detector semantics).
    pub interface: u8,
    pub usage_page: u16,
}
fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && (d.interface == 255 || i32::from(d.interface) == i.interface)
            && (d.usage_page == 65535 || d.usage_page == i.usage_page)
    })
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    // Only wired mice on the hardware-controller handler are claimed. The
    // simulation covers their open, probe, software-mode and colour framing.
    let claimed = d.filter(|x| {
        x.handler == "DetectCorsairV2HardwareControllers"
            && crate::session::MICE.iter().any(|m| m.pid == x.pid)
    });
    Identification {
        supported: claimed.is_some(),
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::Mouse),
        reason: if claimed.is_some() {
            None
        } else if d.is_some() {
            Some("Corsair V2 detector is inventoried but its protocol is not ported".into())
        } else {
            Some("no Corsair V2 HID detector for this interface".into())
        },
    }
}
