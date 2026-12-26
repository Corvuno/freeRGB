// SPDX-License-Identifier: GPL-2.0-or-later
//! Ducky packets of upstream DuckyKeyboardController.cpp. Every packet is a
//! 65-byte report with report ID 0x00 at byte 0, sent with `write` (upstream
//! `hid_write`).

pub const REPORT_LEN: usize = 65;
/// Upstream colour buffer: 155 keys x 3 bytes.
pub const COLOUR_BYTES: usize = 155 * 3;

fn blank() -> Vec<u8> {
    vec![0u8; REPORT_LEN]
}

/// `SendInitialize`: `00 41 01`.
pub fn init() -> Vec<u8> {
    let mut b = blank();
    b[1] = 0x41;
    b[2] = 0x01;
    b
}

/// `SendInitializeColorPacket`.
pub fn colour_start() -> Vec<u8> {
    let mut b = blank();
    b[1] = 0x56;
    b[2] = 0x81;
    b[5] = 0x01;
    b[9] = 0x08;
    b[0x0D..0x11].copy_from_slice(&[0xAA; 4]);
    b
}

/// `SendColorDataPacket(packet_id, data)`: returns the packet and the bytes used.
/// Packet 0 carries its data from byte 0x19, the others from byte 0x05.
pub fn colour_data(packet_id: u8, data: &[u8]) -> (Vec<u8>, usize) {
    let mut b = blank();
    b[1] = 0x56;
    b[2] = 0x83;
    b[3] = packet_id;
    let start = if packet_id == 0 {
        b[5] = 0x01;
        b[9] = 0x80;
        b[10] = 0x01;
        b[12] = 0xC1;
        b[0x11..0x15].copy_from_slice(&[0xFF; 4]);
        0x19
    } else {
        0x05
    };
    let used = (REPORT_LEN - start).min(data.len());
    b[start..start + used].copy_from_slice(&data[..used]);
    (b, used)
}

/// `SendTerminateColorPacket`: `00 51 28 .. FF` at byte 5.
pub fn colour_end() -> Vec<u8> {
    let mut b = blank();
    b[1] = 0x51;
    b[2] = 0x28;
    b[5] = 0xFF;
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_and_end_bytes() {
        assert_eq!(&init()[..3], [0, 0x41, 1]);
        assert_eq!(&colour_end()[..6], [0, 0x51, 0x28, 0, 0, 0xFF]);
    }

    #[test]
    fn first_data_packet_has_header_and_40_bytes() {
        let data = vec![7u8; 465];
        let (p, used) = colour_data(0, &data);
        assert_eq!(used, 40);
        assert_eq!(&p[1..4], [0x56, 0x83, 0]);
        assert_eq!(p[0x19], 7);
        assert_eq!(p[0x11], 0xFF);
    }

    #[test]
    fn later_packets_carry_60_bytes() {
        let data = vec![9u8; 465];
        let (p, used) = colour_data(3, &data);
        assert_eq!(used, 60);
        assert_eq!(p[3], 3);
        assert_eq!(p[5], 9);
    }
}
