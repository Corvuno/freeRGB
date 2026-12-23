// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `HyperXAlloyOrigins60and65ControllerDetect.cpp` at bbc77470.
//! All rows are `REGISTER_HID_DETECTOR_I`, so there is no usage page filter (usage_page 0).
//! Upstream registers interface 3 on Windows only and interface 0 on every other system
//! (`#ifdef _WIN32`), so each target gets one set.

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
}

#[cfg(windows)]
pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Alloy Origins 60",
        vid: 0x0951,
        pid: 0x1734,
        interface: 3,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins 60 (HP)",
        vid: 0x03F0,
        pid: 0x0C8E,
        interface: 3,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins 65 (HP)",
        vid: 0x03F0,
        pid: 0x038F,
        interface: 3,
        usage_page: 0,
    },
];

#[cfg(not(windows))]
pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Alloy Origins 60",
        vid: 0x0951,
        pid: 0x1734,
        interface: 0,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins 60 (HP)",
        vid: 0x03F0,
        pid: 0x0C8E,
        interface: 0,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins 65 (HP)",
        vid: 0x03F0,
        pid: 0x038F,
        interface: 0,
        usage_page: 0,
    },
];
