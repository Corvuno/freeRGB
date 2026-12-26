// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use crate::laptops::LAPTOPS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo, PlatformIdentity};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
}
/// The collection that carries report 0x5D. Upstream names it for the Strix
/// SCAR rows; for the Aura Core rows it tries every collection until one answers.
pub const USAGE_PAGE: u16 = 0xff31;
pub const USAGE: u16 = 0x79;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `AuraCoreController`: four zones.
    Zones,
    /// `AsusAuraCoreLaptopController`: single keys, for this mainboard name.
    Laptop(&'static str),
}

/// PID 0x1866 is listed for both controllers. A laptop with a key table gets the
/// key controller, any other the zones. Without its table, 0x19B6 is refused.
pub fn family(i: &InterfaceInfo, platform: Option<&PlatformIdentity>) -> Option<Family> {
    if i.vid != 0x0b05 || (i.usage_page, i.usage) != (USAGE_PAGE, USAGE) {
        return None;
    }
    let board = platform
        .and_then(|p| p.board_name.as_deref())
        .and_then(|name| LAPTOPS.iter().find(|l| l.board == name))
        .map(|l| Family::Laptop(l.board));
    match i.pid {
        0x1866 => board.or(Some(Family::Zones)),
        0x1854 | 0x1869 => Some(Family::Zones),
        0x19b6 => board,
        _ => None,
    }
}

/// Without a platform this is a pure table lookup, as for the device catalog.
pub fn identify(i: &InterfaceInfo, platform: Option<&PlatformIdentity>) -> Identification {
    let d = DETECTORS.iter().find(|d| (d.vid, d.pid) == (i.vid, i.pid));
    let known = d.is_some() && (i.usage_page, i.usage) == (USAGE_PAGE, USAGE);
    let family = family(i, platform);
    let supported = known && (platform.is_none() || family.is_some());
    Identification {
        supported,
        model: match family {
            Some(Family::Laptop(board)) => Some(format!("ASUS ROG Strix {board}")),
            _ => d.map(|x| x.name.into()),
        },
        kind: d.map(|_| DeviceKind::Laptop),
        reason: (!supported).then(|| {
            if known {
                "no key table for this laptop model".into()
            } else {
                "not the lighting interface of a known ASUS Aura Core device".into()
            }
        }),
    }
}
