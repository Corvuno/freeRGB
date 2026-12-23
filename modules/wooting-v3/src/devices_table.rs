// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `WootingKeyboardControllerDetect.cpp` at bbc77470.
//! New Wooting VID 31E3. Each base PID registers three USB PIDs (XINP = base, DINP = base|1,
//! NONE = base|2). The V3 controller is chosen by usage page 0xFF55. Legacy VID 03EB is V1 and is not here.

pub const NEW_VID: u16 = 0x31E3;
pub const USAGE_PAGE_V3: u16 = 0xFF55;

/// Base PIDs and the model name. Layout is chosen by `pid & 0xFFF0` as upstream does.
pub const BASES: &[(u16, &str)] = &[
    (0x1100, "Wooting One"),
    (0x1200, "Wooting Two"),
    (0x1210, "Wooting Two Lekker Edition"),
    (0x1220, "Wooting Two HE"),
    (0x1230, "Wooting Two HE (ARM)"),
    (0x1300, "Wooting 60HE"),
    (0x1310, "Wooting 60HE (ARM)"),
    (0x1320, "Wooting 60HE+"),
    (0x1340, "Wooting 60HEv2"),
    (0x1400, "Wooting 80HE"),
    (0x1510, "Wooting UwU RGB"),
];
