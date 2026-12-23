// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};
#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub handler: &'static str,
    pub vid: u16,
    pub pid: u16,
    /// 255 = any interface; 65535 = any usage page.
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
    let supported = d.is_some_and(|d| d.handler == "DetectSinowealthKeyboard10c") && i.usage == 1;
    Identification {
        supported,
        model: d.map(|x| x.name.into()),
        kind: d.map(|d| kind(d.handler)),
        reason: (!supported).then(|| reason(d.map(|d| d.handler)).into()),
    }
}
fn kind(handler: &str) -> DeviceKind {
    if handler.contains("Keyboard") {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Mouse
    }
}
fn reason(handler: Option<&str>) -> &'static str {
    match handler {
        None => "no Sinowealth HID detector for this interface",
        Some("DetectSinowealthKeyboard10c") => "only the usage 1 collection is driven",
        Some("DetectSinowealthKeyboard" | "DetectSinowealthKeyboard16") => {
            "disabled upstream: the ids are shared with keyboards it has bricked"
        }
        Some(_) => "upstream only changes this device's saved settings; not ported",
    }
}
