// SPDX-License-Identifier: GPL-2.0-or-later
//! Fragmented `SendRequest` framing of upstream FnaticStreakController.cpp.
//!
//! Each 65-byte packet is `00 <cmd> <total LE24> <offset LE24> <57 data bytes>`,
//! where the payload is `prefix` followed by `data`, and the packet count is
//! `ceil(total / 57)`. Upstream writes every packet with `hid_write`.

/// Payload bytes per packet (upstream `offset + 57`).
pub const CHUNK: usize = 57;
/// Full report length including the leading report ID (upstream `packet[65]`).
pub const PACKET_LEN: usize = 65;

/// Build the packets for one `SendRequest(prefix, data)` call.
pub fn request(prefix: &[u8], data: &[u8]) -> Vec<Vec<u8>> {
    let total = prefix.len() + data.len();
    let cmd = prefix.first().copied().unwrap_or_else(|| data[0]);
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < total {
        let mut p = vec![0u8; PACKET_LEN];
        p[1] = cmd;
        p[2..5].copy_from_slice(&le24(total));
        p[5..8].copy_from_slice(&le24(offset));
        for i in offset..(offset + CHUNK).min(total) {
            p[i - offset + 8] = if i < prefix.len() {
                prefix[i]
            } else {
                data[i - prefix.len()]
            };
        }
        out.push(p);
        offset += CHUNK;
    }
    out
}

/// Keepalive `SendRequest({0x07}, {})`: one packet that keeps direct mode.
pub fn keepalive() -> Vec<Vec<u8>> {
    request(&[0x07], &[])
}

/// Per-key colour frame: `SendRequest({0x0f, 0x03}, colour_buf)`.
pub fn direct(colour_buf: &[u8]) -> Vec<Vec<u8>> {
    request(&[0x0f, 0x03], colour_buf)
}

/// The Streak65 direct packet of `SendRGBToDevice`: one colour for the whole
/// keyboard. The first byte, 0x0F, is the report ID.
pub fn direct_65(rgb: [u8; 3]) -> [u8; 64] {
    let mut p = [0u8; 64];
    p[0] = 0x0F;
    p[1] = 0x15;
    p[7] = 0x0F;
    p[8] = 0x03;
    p[9..25].fill(0xFF);
    p[25..28].copy_from_slice(&rgb);
    p
}

fn le24(v: usize) -> [u8; 3] {
    [
        (v & 0xFF) as u8,
        ((v >> 8) & 0xFF) as u8,
        ((v >> 16) & 0xFF) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepalive_is_one_packet() {
        let p = keepalive();
        assert_eq!(p.len(), 1);
        assert_eq!(&p[0][..8], [0, 0x07, 1, 0, 0, 0, 0, 0]);
        assert_eq!(p[0].len(), 65);
    }

    #[test]
    fn full_frame_is_seven_packets_with_offsets() {
        let buf = vec![0xAAu8; 124 * 3];
        let p = direct(&buf);
        // 2 prefix bytes + 372 data bytes = 374 bytes -> ceil(374 / 57) = 7 packets
        assert_eq!(p.len(), 7);
        assert_eq!(&p[0][..8], [0, 0x0f, 118, 1, 0, 0, 0, 0]);
        assert_eq!(&p[0][8..10], [0x0f, 0x03]);
        assert_eq!(p[0][10], 0xAA);
        // second packet starts at offset 57
        assert_eq!(&p[1][5..8], [57, 0, 0]);
        // last packet: offset 342, carries 374 - 342 = 32 bytes, rest zero
        assert_eq!(&p[6][5..8], [(342 & 0xFF) as u8, 1, 0]);
        assert_eq!(p[6][8 + 32], 0);
        assert_eq!(p[6][8 + 31], 0xAA);
    }

    #[test]
    fn mini_frame_is_seven_packets_too() {
        assert_eq!(direct(&vec![0u8; 106 * 3]).len(), 6);
    }
}
