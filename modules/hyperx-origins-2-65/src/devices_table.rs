// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector row from upstream `HyperXOrigins2_65ControllerDetect.cpp` at bbc77470.
//! `REGISTER_HID_DETECTOR_I` on every system, so no usage page filter (usage_page 0).

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
}

pub const DETECTORS: &[Row] = &[Row {
    name: "HyperX Origins 2 65 (HP)",
    vid: 0x03F0,
    pid: 0x0CC2,
    interface: 3,
    usage_page: 0,
}];
