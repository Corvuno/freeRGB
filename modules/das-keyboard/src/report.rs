// SPDX-License-Identifier: GPL-2.0-or-later
//! Das Keyboard feature-report framing of upstream DasKeyboardController.cpp
//! (modern transfer): `01 <payload> <xor checksum>` sent with
//! `send_feature`, and replies read as 8-byte feature reports.

/// Build the feature report for one payload: `01`, payload, XOR checksum.
pub fn feature(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 2);
    out.push(0x01);
    out.extend_from_slice(payload);
    out.push(payload.iter().fold(0u8, |a, b| a ^ b));
    out
}

/// Handshake payload `EA 02 B0`.
pub fn init() -> Vec<u8> {
    vec![0xEA, 0x02, 0xB0]
}

/// Apply payload `EA 03 78 0A`.
pub fn apply() -> Vec<u8> {
    vec![0xEA, 0x03, 0x78, 0x0A]
}

/// Colour payload for key `key` (< 130): `EA 08 78 08 key mode r g b`.
/// Key 130 is the Q button: `EA 06 78 06 r g b` (no key id or mode).
pub fn colour(key: u8, mode: u8, r: u8, g: u8, b: u8) -> Vec<u8> {
    if key < 130 {
        vec![0xEA, 0x08, 0x78, 0x08, key, mode, r, g, b]
    } else {
        vec![0xEA, 0x06, 0x78, 0x06, r, g, b]
    }
}

/// Parse the replies of upstream `ReceiveData`: 8-byte reports whose first
/// byte is a continuation flag; the concatenated bytes must XOR to zero, and
/// byte 1 is the payload length (+2 for the header). Returns the payload bytes.
pub fn parse_reply(reports: &[[u8; 8]]) -> Option<Vec<u8>> {
    let buf: Vec<u8> = reports.iter().flat_map(|r| r.iter().copied()).collect();
    if buf.iter().fold(0u8, |a, b| a ^ b) != 0 || buf.len() < 2 {
        return None;
    }
    let size = buf[1] as usize;
    if size == 0 || size + 2 > buf.len() {
        return None;
    }
    Some(buf[2..2 + size - 1].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_report_has_checksum() {
        let f = feature(&colour(5, 1, 0x10, 0x20, 0x30));
        assert_eq!(f[0], 1);
        assert_eq!(&f[1..10], [0xEA, 0x08, 0x78, 0x08, 5, 1, 0x10, 0x20, 0x30]);
        let x = [0xEA, 0x08, 0x78, 0x08, 5, 1, 0x10, 0x20, 0x30]
            .iter()
            .fold(0u8, |a, b| a ^ b);
        assert_eq!(f[10], x);
        assert_eq!(f.len(), 11);
    }

    #[test]
    fn q_button_uses_short_packet() {
        assert_eq!(
            colour(130, 1, 1, 2, 3),
            vec![0xEA, 0x06, 0x78, 0x06, 1, 2, 3]
        );
    }

    #[test]
    fn apply_and_init_payloads() {
        assert_eq!(apply(), vec![0xEA, 0x03, 0x78, 0x0A]);
        assert_eq!(init(), vec![0xEA, 0x02, 0xB0]);
    }

    #[test]
    fn reply_parses_when_xor_is_zero() {
        // header byte 0 = flag, byte 1 = size 4, payload 'A','B','C' + NUL
        let mut r = [0u8; 8];
        r[0] = 0x00;
        r[1] = 4;
        r[2..5].copy_from_slice(b"ABC");
        let x = r[..7].iter().fold(0u8, |a, b| a ^ b);
        r[7] = x;
        let p = parse_reply(&[r]).unwrap();
        assert_eq!(&p[..3], b"ABC");
    }

    #[test]
    fn reply_with_bad_checksum_is_refused() {
        let r = [0u8, 4, 1, 2, 3, 4, 5, 6];
        assert!(parse_reply(&[r]).is_none());
    }
}
