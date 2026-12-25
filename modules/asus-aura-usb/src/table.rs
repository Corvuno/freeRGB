// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `DetectAsusAuraUSBAddressable` and `DetectAsusAuraUSBTerminal`
    Addressable,
    /// `DetectAsusAuraUSBKeyboards`, `SCOPE_TKL_LAYOUT`
    ScopeTkl,
    /// `DetectAsusAuraTUFUSBKeyboard`
    Tuf,
    /// The same controller, with its own layouts and mode changes.
    Claymore,
    /// See [`crate::extra`].
    Extra(crate::extra::Extra),
}
/// The driven family of an interface, if any.
pub fn family(i: &InterfaceInfo) -> Option<Family> {
    match (i.vid, i.pid) {
        (0x0b05, 0x1867 | 0x1872 | 0x18a3 | 0x18a5 | 0x1889) => Some(Family::Addressable),
        (0x0b05, 0x190c | 0x1954 | 0x19d0 | 0x1a05)
            if i.interface == 1 && i.usage_page == 0xff00 =>
        {
            Some(Family::ScopeTkl)
        }
        _ if crate::tuf::is_claymore(i) => Some(Family::Claymore),
        _ => crate::extra::controller(i)
            .map(Family::Extra)
            .or_else(|| crate::tuf::model(i).map(|_| Family::Tuf)),
    }
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && (d.interface < 0 || (d.interface == i.interface && d.usage_page == i.usage_page))
    });
    let family = family(i);
    Identification {
        supported: family.is_some(),
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| match family {
            Some(Family::ScopeTkl | Family::Tuf | Family::Claymore) => DeviceKind::Keyboard,
            Some(Family::Extra(x)) => x.kind(),
            _ => DeviceKind::LightingController,
        }),
        reason: family.is_none().then(|| {
            if d.is_some() {
                "this ASUS Aura controller or interface is not ported".into()
            } else {
                "no ASUS Aura HID detector for this interface".into()
            }
        }),
    }
}
