// SPDX-License-Identifier: GPL-2.0-or-later
//! Lian Li GA II Trinity direct colour, ported from OpenRGB
//! `LianLiGAIITrinityController` (`GetControllerInfo`, `GetRGBControlPacketTemplate`,
//! `SetRGB`, `SetMode_StaticColor`) at bbc77470a7cba56af60989e54ba910d5ac66a3ac.
//! Only the static-colour mode that Direct uses is sent. No fan command and no
//! command that saves to the controller.

/// `PT_FIRMWARE_INFO` (firmware query) and `PT_RGB_CONTROL` packet types.
pub const PT_FIRMWARE_INFO: u8 = 0x86;
pub const PT_RGB_CONTROL: u8 = 0x83;
/// `M_STATIC_COLOR`.
pub const M_STATIC_COLOR: u8 = 0x03;
/// `R_BOTH`: inner and outer ring.
pub const R_BOTH: u8 = 0x02;
/// `B_50`: brightness the Direct mode starts with.
pub const B_50: u8 = 0x02;
pub const REPORT_LEN: usize = 64;

/// Firmware information request sent when the controller is opened.
pub fn firmware_query() -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0x01;
    p[1] = PT_FIRMWARE_INFO;
    p
}

/// Static-colour report: inner ring colour at 0x0A..0x0C, outer ring at 0x0D..0x0F.
pub fn static_colour(inner: (u8, u8, u8), outer: (u8, u8, u8)) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0x01;
    p[1] = PT_RGB_CONTROL;
    p[5] = 0x13;
    p[6] = R_BOTH;
    p[7] = M_STATIC_COLOR;
    p[8] = B_50;
    p[0x0A] = inner.0;
    p[0x0B] = inner.1;
    p[0x0C] = inner.2;
    p[0x0D] = outer.0;
    p[0x0E] = outer.1;
    p[0x0F] = outer.2;
    p
}
