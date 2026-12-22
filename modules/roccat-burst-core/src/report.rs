// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

/// Control-mode packet, upstream `RoccatBurstController::SwitchControl(true)`.
pub fn enable_direct() -> [u8; 6] {
    [0x0E, 0x06, 0x01, 0x01, 0x00, 0xFF]
}

/// Direct-colour packet, upstream `RoccatBurstController::SendDirect`:
/// report 0x0D, byte 0x0B, then R, G, B per LED from byte 2 on (11 bytes).
/// Upstream writes one triplet per LED; the Burst Pro has two LEDs (bytes 2..8).
pub fn direct(colors: &[Rgb]) -> [u8; 11] {
    let mut b = [0u8; 11];
    b[0] = 0x0D;
    b[1] = 0x0B;
    for (i, c) in colors.iter().take(2).enumerate() {
        b[2 + 3 * i] = c.r;
        b[3 + 3 * i] = c.g;
        b[4 + 3 * i] = c.b;
    }
    b
}
