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
/// True when upstream opens this interface with its software controller. Behind a
/// receiver, the receiver's own row decides, not the paired mouse.
pub fn software_controller(i: &InterfaceInfo) -> bool {
    detector(i).is_some_and(|d| d.handler == "DetectCorsairV2SoftwareControllers")
}

/// Upstream name of a device that is known only by its reported PID.
pub fn device_name(pid: u16) -> Option<&'static str> {
    DETECTORS
        .iter()
        .find(|d| d.pid == pid)
        .map(|d| d.name.trim_end_matches(" (Wired)"))
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    // Claimed: the devices in the session tables and the receivers, each on the handler
    // upstream registers it with. The simulation covers open, probe,
    // software mode, colour framing and the keepalive tick.
    let kind = d.and_then(|x| {
        if crate::session::RECEIVER_PIDS.contains(&x.pid) {
            // The paired device is only known once the receiver has been asked.
            Some(DeviceKind::Mouse)
        } else if x.handler == "DetectCorsairV2HardwareControllers"
            && crate::session::matrix_layout(x.pid).is_some()
        {
            Some(DeviceKind::Keyboard)
        } else if x.handler == "DetectCorsairV2HardwareControllers"
            && crate::session::MICE.iter().any(|m| m.pid == x.pid)
        {
            Some(DeviceKind::Mouse)
        } else if x.handler == "DetectCorsairV2SoftwareControllers"
            && crate::session::is_keyboard_pid(x.pid)
        {
            Some(DeviceKind::Keyboard)
        } else if x.handler == "DetectCorsairV2SoftwareControllers" {
            crate::session::software_device(x.pid).map(|d| {
                if d.mousemat {
                    DeviceKind::Mousemat
                } else {
                    DeviceKind::Mouse
                }
            })
        } else {
            None
        }
    });
    Identification {
        supported: kind.is_some(),
        model: d.map(|x| x.name.into()),
        kind: kind.or_else(|| d.map(|_| DeviceKind::Accessory)),
        reason: if kind.is_some() {
            None
        } else if d.is_some() {
            Some("Corsair V2 detector is inventoried but its protocol is not ported".into())
        } else {
            Some("no Corsair V2 HID detector for this interface".into())
        },
    }
}
