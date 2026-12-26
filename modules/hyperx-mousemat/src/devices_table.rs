// SPDX-License-Identifier: GPL-2.0-or-later
// Hand-written from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac, Controllers/HyperXMousematController/HyperXMousematControllerDetect.cpp.
use crate::table::Detector;

pub const DETECTORS: &[Detector] = &[
    Detector {
        name: "HyperX Fury Ultra",
        vid: 0x0951,
        pid: 0x1705,
        interface: 0,
        usage_page: 0,
        usage: 0,
        leds: 20,
    },
    Detector {
        name: "HyperX Pulsefire Mat",
        vid: 0x03f0,
        pid: 0x0f8d,
        interface: 1,
        usage_page: 0xff90,
        usage: 0xff00,
        leds: 20,
    },
    Detector {
        name: "HyperX Pulsefire Mat RGB Mouse Pad XL",
        vid: 0x0951,
        pid: 0x1741,
        interface: 1,
        usage_page: 0xff90,
        usage: 0xff00,
        leds: 2,
    },
    Detector {
        name: "HyperX Pulsefire Mat RGB Mouse Pad XL",
        vid: 0x0951,
        pid: 0x1741,
        interface: 0,
        usage_page: 0x0c,
        usage: 0x01,
        leds: 2,
    },
];
