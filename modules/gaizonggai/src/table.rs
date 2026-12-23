// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: u8,
    /// Fixed zone LED counts from the upstream SetupZones; 0 marks a
    /// device-derived count (LightBoard/RGB HUB rows need flash/channel reads).
    pub leds: usize,
}

/// PIDs whose colour packets are ported from upstream `SendColors`.
/// Dial is left out: upstream sends 63 bytes for a 4-LED tail, so the bytes
/// past the real LEDs are uninitialised memory upstream and cannot be copied.
/// LightBoard and RGB HUB need flash reads and channel-length writes, which
/// this module never does.
pub const DIRECT_PIDS: &[u16] = &[0x4700, 0x4701, 0x4770, 0x4771, 0x4772];

fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS
        .iter()
        .find(|d| d.vid == i.vid && d.pid == i.pid && i32::from(d.interface) == i.interface)
}

pub fn direct_leds(pid: u16) -> Option<usize> {
    if !DIRECT_PIDS.contains(&pid) {
        return None;
    }
    DETECTORS.iter().find(|d| d.pid == pid).map(|d| d.leds)
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    let direct = d.is_some_and(|x| DIRECT_PIDS.contains(&x.pid));
    Identification {
        supported: direct,
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::Keyboard),
        reason: Some(if direct {
            "GaiZhongGai direct colour packets (simulated only)".into()
        } else if d.is_some() {
            "GaiZhongGai detector is inventoried but its controller-specific protocol is not ported"
                .into()
        } else {
            "no GaiZhongGai HID detector for this interface".into()
        }),
    }
}
