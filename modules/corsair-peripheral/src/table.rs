// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
}
pub fn supported_pid(pid: u16) -> bool {
    matches!(
        pid,
        0x1b34
            | 0x1b74
            | 0x1b3c
            | 0x1b75
            | 0x1b5d
            | 0x1b12
            | 0x1b2e
            | 0x1b5a
            | 0x1b5c
            | 0x1b1e
            | 0x1b3e
            | 0x1b8b
            | 0x1b2f
            | 0x1b32
            | 0x1b3b
            | 0x0a34
    )
}
/// Keyboards that upstream drives with the lighting control write alone. The
/// K55, K68 RGB, K70 MK.2 family, Strafe MK.2 and K95 Platinum also need key
/// mapping writes and stay unported, see PROVENANCE.md.
pub fn keyboard_layout(pid: u16) -> Option<&'static crate::layouts::Layout> {
    use crate::layouts::{K70_LUX_RGB, K95, NORMAL};
    match pid {
        0x1b11 => Some(&K95),
        0x1b33 => Some(&K70_LUX_RGB),
        0x1b13 | 0x1b17 | 0x1b20 | 0x1b36 | 0x1b37 | 0x1b39 | 0x1b3f | 0x1b44 | 0x1ba5 | 0x1bc6 => {
            Some(&NORMAL)
        }
        _ => None,
    }
}
fn kind_for(pid: u16) -> DeviceKind {
    match pid {
        0x1b3b | 0x0a34 => DeviceKind::LightingController,
        p if keyboard_layout(p).is_some() => DeviceKind::Keyboard,
        _ => DeviceKind::Mouse,
    }
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = DETECTORS.iter().find(|d| d.vid == i.vid && d.pid == i.pid);
    if let Some(d) = d {
        // Keyboards only on the vendor interface upstream opens.
        if supported_pid(d.pid) || (keyboard_layout(d.pid).is_some() && i.usage_page == 0xffc2) {
            return Identification {
                supported: true,
                model: Some(d.name.into()),
                kind: Some(kind_for(d.pid)),
                reason: None,
            };
        }
    }
    Identification {
        supported: false,
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::Accessory),
        reason: Some(if d.is_some() {
            "Corsair peripheral detector is inventoried; this keyboard is not ported or this is not its lighting interface".into()
        } else {
            "no Corsair peripheral HID detector for this VID/PID".into()
        }),
    }
}
/// The interface `--list-devices` asks `identify` about: the keyboards only
/// count on the vendor page upstream opens.
pub fn catalog_interface(d: &Detector) -> InterfaceInfo {
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: 0,
        usage_page: keyboard_layout(d.pid).map_or(0, |_| 0xffc2),
        usage: 0,
        product: None,
    }
}
pub fn handler(i: &InterfaceInfo) -> Option<&'static str> {
    DETECTORS
        .iter()
        .find(|d| d.vid == i.vid && d.pid == i.pid)
        .map(|d| d.handler)
}
