// SPDX-License-Identifier: GPL-2.0-or-later
// Hand-written from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac, Controllers/ValkyrieKeyboardController/ValkyrieKeyboardControllerDetect.cpp.
use crate::table::Detector;

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "Valkyrie VK99 Pro",
        vid: 0x05ac,
        pid: 0x024f,
        interface: 3,
        usage_page: 0xff13,
        usage: 0x0001,
        leds: 98,
    },
    Detector {
        name: "Valkyrie VK99",
        vid: 0x05ac,
        pid: 0x024f,
        interface: 2,
        usage_page: 0xff13,
        usage: 0x0001,
        leds: 102,
    },
];
