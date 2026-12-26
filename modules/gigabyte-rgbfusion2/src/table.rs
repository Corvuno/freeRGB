// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
}
fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid && d.pid == i.pid && d.usage_page == i.usage_page && d.usage == i.usage
    })
}
pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    Identification {
        // Inventory only: the built-in adapter drives the ARGB headers, and the
        // onboard zones stay locked. PROVENANCE.md has the reasons.
        supported: false,
        model: d.map(|x| x.name.into()),
        kind: d.map(|_| DeviceKind::LightingController),
        reason: Some(if d.is_some() {
            "the ARGB headers are driven by freeRGB itself; onboard zones are not ported (see PROVENANCE.md)"
                .into()
        } else {
            "no Gigabyte RGB Fusion 2 USB HID detector for this interface".into()
        }),
    }
}
