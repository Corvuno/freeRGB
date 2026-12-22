// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
/// upstream: LenovoMotherboardController.cpp SetMode (Static mode, mapped as Direct).
/// Two feature reports: the zone settings, then the same settings under 0x28 0x06.
pub const REPORT_LEN: usize = 64;
pub fn direct(zone_value: u8, c: Rgb) -> [[u8; REPORT_LEN]; 2] {
    let settings = [zone_value, 0x01, 0x01, 0x04, c.r, c.g, c.b]; // static, slowest, brightest
    let mut first = [0u8; REPORT_LEN];
    first[0] = 0xCC;
    first[1..8].copy_from_slice(&settings);
    let mut second = [0u8; REPORT_LEN];
    second[..3].copy_from_slice(&[0xCC, 0x28, 0x06]);
    second[33..40].copy_from_slice(&settings);
    [first, second]
}
