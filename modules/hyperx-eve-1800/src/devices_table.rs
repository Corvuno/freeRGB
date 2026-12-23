// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector row from upstream `HyperXEve1800ControllerDetect.cpp` at bbc77470.
//! `REGISTER_HID_DETECTOR_I`, so no usage page filter (usage_page 0).

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
}

pub const DETECTORS: &[Row] = &[Row {
    name: "HyperX Eve 1800 (HP)",
    vid: 0x03F0,
    pid: 0x08C2,
    interface: 2,
    usage_page: 0,
}];
