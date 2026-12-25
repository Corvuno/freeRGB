// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

/// One HID collection that can carry long HID++ reports for a supported mouse.
#[derive(Debug, PartialEq, Eq)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: u16,
    pub usage: u16,
    /// The mouse is one of the devices paired to this receiver.
    pub receiver: bool,
}

/// On Windows the long reports (0x11) have their own collection, usage 2.
/// The receiver is shared by several Logitech products, so `initialize` also
/// checks the name of the paired device before it writes any lighting command.
pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "Logitech G502 X PLUS (wireless)",
        vid: 0x046D,
        pid: 0xC547,
        interface: Some(2),
        usage_page: 0xFF00,
        usage: 2,
        receiver: true,
    },
    Detector {
        name: "Logitech G502 X PLUS (cable)",
        vid: 0x046D,
        pid: 0xC095,
        interface: None,
        usage_page: 0xFF00,
        usage: 2,
        receiver: false,
    },
];

pub fn device(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && d.interface.is_none_or(|n| n == i.interface)
            && d.usage_page == i.usage_page
            && d.usage == i.usage
    })
}

/// The G915 uses the same receiver, so before setup it is not known which one it is.
pub fn shared_receiver(vid: u16, pid: u16) -> Option<&'static Detector> {
    DETECTORS
        .iter()
        .find(|d| d.receiver && (d.vid, d.pid) == (vid, pid))
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = device(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|d| d.name.into()),
        kind: d.map(|_| DeviceKind::Mouse),
        reason: d
            .is_none()
            .then(|| "no supported Logitech HID++ 2.0 device on this interface".into()),
    }
}
