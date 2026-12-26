// SPDX-License-Identifier: GPL-2.0-or-later
//! Valkyrie packets of upstream ValkyrieKeyboardController.cpp. Colour data
//! goes in 65-byte feature reports with report ID 0x00: each key is 4 bytes
//! `key_code R G B`, 16 keys per report, the last report carries the rest.

pub const REPORT_LEN: usize = 65;

fn blank() -> Vec<u8> {
    vec![0u8; REPORT_LEN]
}

/// `SendInitializeColorPacket`: `00 04 20 .. 08` at byte 9.
pub fn init() -> Vec<u8> {
    let mut b = blank();
    b[1] = 0x04;
    b[2] = 0x20;
    b[9] = 0x08;
    b
}

/// `SendTerminateColorPacket`: a zero report, then `00 04 02`.
pub fn terminate_zero() -> Vec<u8> {
    blank()
}

pub fn terminate() -> Vec<u8> {
    let mut b = blank();
    b[1] = 0x04;
    b[2] = 0x02;
    b
}

/// The 16 (or fewer) keys of packet `i` (0..=6), as upstream lays them out:
/// `keys` holds `[key_code, r, g, b]` for every key, in order.
pub fn colour_packet(keys: &[[u8; 4]], i: usize) -> Vec<u8> {
    let mut b = blank();
    let total = keys.len();
    let count = if i == 6 { total - 96 } else { 16 };
    for index in 0..count {
        let k = keys[i * 16 + index];
        b[index * 4 + 1..index * 4 + 5].copy_from_slice(&k);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_and_terminate_bytes() {
        assert_eq!(&init()[..10], [0, 4, 0x20, 0, 0, 0, 0, 0, 0, 8]);
        assert_eq!(&terminate()[..3], [0, 4, 2]);
        assert!(terminate_zero().iter().all(|b| *b == 0));
    }

    #[test]
    fn first_packet_holds_sixteen_keys_at_stride_four() {
        let keys: Vec<[u8; 4]> = (0..98).map(|n| [n as u8, 1, 2, 3]).collect();
        let p = colour_packet(&keys, 0);
        assert_eq!(&p[1..5], [0, 1, 2, 3]);
        assert_eq!(&p[61..65], [15, 1, 2, 3]);
    }

    #[test]
    fn last_packet_carries_the_remainder() {
        let keys98: Vec<[u8; 4]> = (0..98).map(|n| [n as u8, 0, 0, 0]).collect();
        let p = colour_packet(&keys98, 6);
        assert_eq!(p[1], 96);
        assert_eq!(p[5], 97);
        assert_eq!(p[9], 0, "only two keys in the last packet of the VK99 Pro");
        let keys102: Vec<[u8; 4]> = (0..102).map(|n| [n as u8, 0, 0, 0]).collect();
        assert_eq!(colour_packet(&keys102, 6)[21], 101);
    }
}
