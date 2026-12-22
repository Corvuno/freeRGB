// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `HyperXAlloyOriginsControllerDetect.cpp` at bbc77470.
//! usage_page 0 means "any" (upstream `_I` rows have no usage filter).

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
}

pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Alloy Origins",
        vid: 0x0951,
        pid: 0x16E5,
        interface: 3,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins (HP)",
        vid: 0x03F0,
        pid: 0x0591,
        interface: 3,
        usage_page: 0xFF90,
    },
    Row {
        name: "HyperX Alloy Origins",
        vid: 0x0951,
        pid: 0x16E5,
        interface: 0,
        usage_page: 0,
    },
    Row {
        name: "HyperX Alloy Origins (HP)",
        vid: 0x03F0,
        pid: 0x0591,
        interface: 0,
        usage_page: 0,
    },
];
