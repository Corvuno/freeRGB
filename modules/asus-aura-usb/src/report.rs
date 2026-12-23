// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
pub const REPORT_LEN: usize = 65;
pub const LEDS_PER_PACKET: usize = 20;
pub const FIRMWARE_REQUEST: u8 = 0x82;
pub const CONFIG_REQUEST: u8 = 0xb0;
const KEYS_PER_PACKET: usize = 15;

pub fn request(command: u8) -> [u8; REPORT_LEN] {
    let mut p = [0; REPORT_LEN];
    p[0] = 0xec;
    p[1] = command;
    p
}
/// `AuraAddressableController::SendEffect` with the direct mode number.
pub fn addressable_direct_mode(channel: u8) -> [u8; REPORT_LEN] {
    let mut p = [0; REPORT_LEN];
    p[..5].copy_from_slice(&[0xec, 0x3b, channel, 0, 0xff]);
    p
}
/// `AuraUSBController::SendDirect`; the last report carries the apply flag.
pub fn direct_packets(channel: u8, colors: &[Rgb]) -> Vec<[u8; REPORT_LEN]> {
    let count = colors.len().div_ceil(LEDS_PER_PACKET);
    colors
        .chunks(LEDS_PER_PACKET)
        .enumerate()
        .map(|(n, chunk)| {
            let start = n * LEDS_PER_PACKET;
            let mut p = [0; REPORT_LEN];
            p[0] = 0xec;
            p[1] = 0x40;
            p[2] = channel
                | if start > 255 { 0x10 } else { 0 }
                | if n + 1 == count { 0x80 } else { 0 };
            // upstream: the offset restarts at `start - 256` past one byte
            p[3] = if start > 255 { start - 256 } else { start } as u8;
            p[4] = chunk.len() as u8;
            for (i, c) in chunk.iter().enumerate() {
                p[5 + i * 3..8 + i * 3].copy_from_slice(&[c.r, c.g, c.b]);
            }
            p
        })
        .collect()
}
/// `AuraKeyboardController::SendDirect`: four bytes per key, 15 keys a report.
pub fn keyboard_packets(colors: &[Rgb]) -> Vec<[u8; REPORT_LEN]> {
    let keys: Vec<_> = crate::scope_tkl::LEDS.iter().zip(colors).collect();
    let total = keys.len().div_ceil(KEYS_PER_PACKET) * KEYS_PER_PACKET;
    keys.chunks(KEYS_PER_PACKET)
        .enumerate()
        .map(|(n, chunk)| {
            let mut p = [0; REPORT_LEN];
            p[1] = 0xc0;
            p[2] = 0x81;
            p[3] = (total - n * KEYS_PER_PACKET) as u8;
            p[5..].fill(0xff);
            for (i, (&(code, ..), c)) in chunk.iter().enumerate() {
                p[5 + i * 4..9 + i * 4].copy_from_slice(&[code, c.r, c.g, c.b]);
            }
            p
        })
        .collect()
}
