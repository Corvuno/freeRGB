// SPDX-License-Identifier: GPL-2.0-or-later
//! Detector rows from upstream `WootingKeyboardControllerDetect.cpp` at bbc77470.
//! Legacy Wooting VID 03EB with V1 firmware. Upstream registers two rows, both with usage page 0x1337.
//! The layout follows the PID as upstream does: 0xFF01 is TKL, 0xFF02 is full size.

pub const OLD_VID: u16 = 0x03EB;
pub const USAGE_PAGE_V1: u16 = 0x1337;

/// Legacy PIDs and the model name.
pub const LEGACY: &[(u16, &str)] = &[
    (0xFF01, "Wooting One (Legacy)"),
    (0xFF02, "Wooting Two (Legacy)"),
];
