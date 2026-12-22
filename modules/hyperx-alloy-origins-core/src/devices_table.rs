// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `HyperXAlloyOriginsCoreControllerDetect.cpp` at bbc77470.
//! Interface 2, no usage filter.

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
}

pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Alloy Origins Core",
        vid: 0x0951,
        pid: 0x16E6,
        interface: 2,
    },
    Row {
        name: "HyperX Alloy Origins Core (HP)",
        vid: 0x03F0,
        pid: 0x098F,
        interface: 2,
    },
];

/// Key values in LED order, upstream `hyperx_core_default_values` (ANSI, no overlay).
pub const KEY_VALUES: [u8; 89] = [
    0, 1, 2, 3, 4, 5, 6, 7, 48, 49, 50, 51, 52, 53, 54, 55, 8, 9, 10, 11, 12, 13, 14, 15, 16, 56,
    57, 58, 59, 60, 61, 62, 63, 17, 18, 19, 20, 21, 22, 23, 24, 64, 65, 66, 67, 68, 69, 70, 71, 72,
    25, 26, 27, 28, 29, 30, 31, 32, 73, 74, 75, 76, 77, 78, 33, 34, 35, 36, 37, 38, 39, 40, 79, 80,
    81, 82, 84, 85, 41, 42, 43, 45, 86, 87, 88, 89, 90, 91, 92,
];
