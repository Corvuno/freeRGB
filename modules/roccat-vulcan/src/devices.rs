// SPDX-License-Identifier: GPL-2.0-or-later
//! Detectors and per-model packet parameters of the Vulcan family.
use freergb_module_api::InterfaceInfo;

pub const CONTROL_INTERFACE: i32 = 1;

pub const VULCAN_II_MINI: u16 = 0x2F09;
pub const VULCAN_II_TKL_PRO: u16 = 0x5001;
const MAGMA: u16 = 0x3124;
const MAGMA_MINI: u16 = 0x69A0;

/// Sizes of the direct frame and of the mode report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wire {
    pub frame_len: usize,
    pub mode_len: usize,
    /// LEDs per colour block: all red, then all green, then all blue.
    pub column: usize,
    pub version: u8,
}

const fn v2(frame_len: usize, mode_len: usize, column: usize) -> Wire {
    Wire {
        frame_len,
        mode_len,
        column,
        version: 2,
    }
}

const V1: Wire = Wire {
    frame_len: 436,
    mode_len: 443,
    column: 12,
    version: 1,
};
const LIGHT_BAR: Wire = v2(64, 26, 5);
const PRO: Wire = v2(384, 371, 12);
const SECOND: Wire = v2(396, 377, 1);

#[derive(Debug, PartialEq)]
pub struct Device {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub control_page: u16,
    pub led_interface: i32,
    pub led_page: u16,
    /// Newer feature report IDs (0x09 information, 0x0E direct mode).
    pub new_reports: bool,
    /// Length of the ready report 0x04.
    pub ready_len: usize,
    pub wire: Wire,
}

const fn old(name: &'static str, vid: u16, pid: u16) -> Device {
    Device {
        name,
        vid,
        pid,
        control_page: 0x000B,
        led_interface: 3,
        led_page: 0x0001,
        new_reports: false,
        ready_len: 3,
        wire: V1,
    }
}

const fn new(name: &'static str, vid: u16, pid: u16, ready_len: usize, wire: Wire) -> Device {
    Device {
        name,
        vid,
        pid,
        control_page: 0xFF01,
        led_interface: 3,
        led_page: 0xFF00,
        new_reports: true,
        ready_len,
        wire,
    }
}

const ROCCAT: u16 = 0x1E7D;
const TURTLE_BEACH: u16 = 0x10F5;

pub const DEVICES: &[Device] = &[
    new("Roccat Magma", ROCCAT, MAGMA, 4, LIGHT_BAR),
    new("Roccat Magma Mini", ROCCAT, MAGMA_MINI, 4, LIGHT_BAR),
    new("Roccat Pyro", ROCCAT, 0x314C, 4, v2(378, 365, 1)),
    old("Roccat Vulcan 100 Aimo", ROCCAT, 0x307A),
    old("Roccat Vulcan 120-Series Aimo", ROCCAT, 0x3098),
    old("Roccat Vulcan TKL", ROCCAT, 0x2FEE),
    new("Roccat Vulcan Pro", ROCCAT, 0x30F7, 4, PRO),
    new("Roccat Vulcan TKL Pro", ROCCAT, 0x311A, 4, PRO),
    new("Roccat Vulcan II", ROCCAT, 0x2F4E, 3, SECOND),
    new("Roccat Vulcan II Max", ROCCAT, 0x2EE2, 3, v2(567, 542, 1)),
    new(
        "Roccat Vulcan II Mini",
        ROCCAT,
        VULCAN_II_MINI,
        3,
        v2(345, 332, 1),
    ),
    new("Turtle Beach Vulcan II", TURTLE_BEACH, 0x501B, 3, SECOND),
    old("Turtle Beach Vulcan II TKL", TURTLE_BEACH, 0x5023),
    Device {
        name: "Turtle Beach Vulcan II TKL Pro",
        vid: TURTLE_BEACH,
        pid: VULCAN_II_TKL_PRO,
        control_page: 0x0001,
        led_interface: 4,
        led_page: 0xFF00,
        new_reports: true,
        ready_len: 3,
        wire: v2(320, 284, 1),
    },
];

impl Device {
    /// These have a light bar instead of keys and report no key layout.
    pub fn has_light_bar(&self) -> bool {
        matches!(self.pid, MAGMA | MAGMA_MINI)
    }
}

pub fn find(i: &InterfaceInfo) -> Option<&'static Device> {
    DEVICES.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && i.interface == CONTROL_INTERFACE
            && i.usage_page == d.control_page
            // Page 1 also holds keyboard and keypad collections.
            && !(i.usage_page == 1 && matches!(i.usage, 6 | 7))
    })
}
