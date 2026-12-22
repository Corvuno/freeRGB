// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

use crate::devices_table::KEY_VALUES;

/// upstream: `unsigned char color_buf[380]`.
pub const COLOR_BUF_LEN: usize = 380;
/// Largest payload per write, upstream `payloadSize = 60`.
pub const PAYLOAD: usize = 60;

/// upstream: `SetLEDsDirect`. Colour `i` goes to key value `KEY_VALUES[i]`.
/// Green, red and blue sit in three planes 16 bytes apart.
pub fn color_buffer(colors: &[Rgb]) -> [u8; COLOR_BUF_LEN] {
    let mut buf = [0u8; COLOR_BUF_LEN];
    for (i, c) in colors.iter().take(KEY_VALUES.len()).enumerate() {
        let v = KEY_VALUES[i] as usize;
        let segment = (v / 12) * 48;
        let sector = ((v / 6) & 1) * 8;
        let sequence = v % 6;
        let pos = segment + sector + sequence;
        buf[pos] = c.g;
        buf[pos + 16] = c.r;
        buf[pos + 32] = c.b;
    }
    buf
}

/// upstream: `SendRGBToDevice`. One write per chunk: `[0, 0xA2, seq, 0, len, data...]`.
/// Each write is `len + 5` bytes long, as upstream `hid_write(dev, packet, payloadSize + 5)`.
pub fn chunks(buf: &[u8; COLOR_BUF_LEN]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut sent = 0usize;
    let mut seq = 0u8;
    while sent < COLOR_BUF_LEN {
        let len = (COLOR_BUF_LEN - sent).min(PAYLOAD);
        let mut p = vec![0u8; len + 5];
        p[1] = 0xA2;
        p[2] = seq;
        p[4] = len as u8;
        p[5..].copy_from_slice(&buf[sent..sent + len]);
        out.push(p);
        sent += len;
        seq = seq.wrapping_add(1);
    }
    out
}

/// upstream: `GetVariant` request, `[0, 0x10, 0...]` (65 bytes). Variant is byte 56 of the reply.
pub fn variant_request() -> [u8; 65] {
    let mut p = [0u8; 65];
    p[1] = 0x10;
    p
}
