// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `HyperXMicrophoneControllerDetect.cpp` at bbc77470.
//! Interface 0, no usage filter (upstream comments the usage page out).

pub struct Row {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
}

pub const DETECTORS: &[Row] = &[
    Row {
        name: "HyperX Quadcast S",
        vid: 0x0951,
        pid: 0x171F,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x0F8B,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x068C,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x0294,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x028C,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x048C,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX Quadcast S",
        vid: 0x03F0,
        pid: 0x0D8B,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
    Row {
        name: "HyperX DuoCast",
        vid: 0x03F0,
        pid: 0x098C,
        interface: 0,
        usage_page: 65535,
        usage: 0,
    },
];
