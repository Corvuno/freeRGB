// SPDX-License-Identifier: GPL-2.0-or-later
// Hand-written from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac, Controllers/DuckyKeyboardController/DuckyKeyboardControllerDetect.cpp and DuckyKeyboardController.h.
use crate::table::Detector;

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "Ducky Shine 7/Ducky One 2 RGB",
        vid: 0x04d9,
        pid: 0x0348,
        interface: 1,
        leds: 132,
    },
    Detector {
        name: "Ducky One 2 RGB TKL",
        vid: 0x04d9,
        pid: 0x0356,
        interface: 1,
        leds: 108,
    },
];
