// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector row from upstream `CoolerMasterControllerDetect.cpp` at bbc77470:
//! `REGISTER_HID_DETECTOR_IPU("Cooler Master ARGB", ..., 0x2516, 0x1011, 0, 0xFF00, 1)`.

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
}

pub const DETECTORS: &[Row] = &[Row {
    name: "Cooler Master ARGB",
    vid: 0x2516,
    pid: 0x1011,
    interface: 0,
    usage_page: 0xFF00,
    usage: 1,
}];

/// upstream `CM_ARGB_FW0023` and `CM_ARGB_FW0028`: the only serials the driver accepts.
pub const SERIAL_FW0023: &str = "A202011171238";
pub const SERIAL_FW0028: &str = "A202105291658";
