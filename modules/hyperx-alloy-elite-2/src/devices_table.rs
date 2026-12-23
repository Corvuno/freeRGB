// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `HyperXAlloyElite2ControllerDetect.cpp` at bbc77470.
//! Windows registers interface 3 with usage page 0xFF90 (`_IP`); every other system
//! registers interface 0 without a usage filter (`_I`). Each target gets only its own set.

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
        name: "HyperX Alloy Elite 2",
        vid: 0x0951,
        pid: 0x1711,
        interface: 3,
        usage_page: 0xFF90,
    },
    Row {
        name: "HyperX Alloy Elite 2 (HP)",
        vid: 0x03F0,
        pid: 0x058F,
        interface: 3,
        usage_page: 0xFF90,
    },
];

#[cfg(not(windows))]
pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Alloy Elite 2",
        vid: 0x0951,
        pid: 0x1711,
        interface: 0,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Elite 2 (HP)",
        vid: 0x03F0,
        pid: 0x058F,
        interface: 0,
        usage_page: 0,
    },
];
