// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

/// Feature-report length upstream: `HYPERX_QUADCAST_S_PACKET_SIZE` = 64 + 1.
pub const REPORT_LEN: usize = 65;

/// upstream: `RGBController` direct path, `HyperXMicrophoneController::SendDirect`.
/// Bytes 1..=4 hold the top colour behind marker 0x81, bytes 5..=8 the bottom one.
pub fn direct(top: Rgb, bottom: Rgb) -> [u8; REPORT_LEN] {
    let mut p = [0u8; REPORT_LEN];
    p[1] = 0x81;
    p[2] = top.r;
    p[3] = top.g;
    p[4] = top.b;
    p[5] = 0x81;
    p[6] = bottom.r;
    p[7] = bottom.g;
    p[8] = bottom.b;
    p
}

/// upstream: `SendToRegister(0xF2, 0, 1)`, the apply step after a direct frame.
pub fn apply() -> [u8; REPORT_LEN] {
    let mut p = [0u8; REPORT_LEN];
    p[1] = 0x04;
    p[2] = 0xF2;
    p[8] = 0;
    p[9] = 1;
    p
}
