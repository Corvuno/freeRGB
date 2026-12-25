// SPDX-License-Identifier: GPL-2.0-or-later
use crate::keys::Key;
use freergb_core::Rgb;

/// Report id 0 followed by the given bytes at their upstream offsets.
fn report(fields: &[(usize, u8)]) -> [u8; 65] {
    let mut p = [0; 65];
    for &(at, value) in fields {
        p[at] = value;
    }
    p
}

/// `SendInitialize`.
pub fn initialize() -> [u8; 65] {
    report(&[
        (1, 0x0e),
        (2, 0x01),
        (4, 0x01),
        (5, 0xad),
        (6, 0x80),
        (7, 0x10),
        (8, 0xa5),
        (10, 0x0a),
        (18, 0x01),
    ])
}

/// `SendCommit`.
pub fn commit() -> [u8; 65] {
    report(&[
        (1, 0x05),
        (2, 0x01),
        (10, 0x10),
        (11, 0x0a),
        (12, 0x01),
        (13, 0x02),
        (14, 0x01),
    ])
}

/// `SendfeatureReport`.
pub fn feature(a: u8, b: u8, c: u8, d: u8) -> [u8; 65] {
    report(&[(1, a), (2, b), (3, c), (4, d)])
}

/// `SendDirectOn`: four keys per report, 15 bytes each, numbered from 1.
pub fn colours(keys: &[Key], colors: &[Rgb]) -> Vec<[u8; 65]> {
    let all: Vec<_> = keys.iter().zip(colors).collect();
    all.chunks(4)
        .enumerate()
        .map(|(n, chunk)| {
            let mut p = report(&[(1, 0x0e), (2, 0x01), (4, n as u8 + 1)]);
            for slot in 0..4 {
                let at = 5 + slot * 15;
                // An unused place keeps the fixed bytes with key and colour 0.
                let (code, c) = chunk
                    .get(slot)
                    .map_or((0, Rgb::new(0, 0, 0)), |(k, &c)| (k.0, c));
                p[at..at + 3].copy_from_slice(&[code, 0x81, 0x00]);
                p[at + 3] = 0xa5;
                p[at + 5..at + 9].copy_from_slice(&[0x0a, c.r, c.g, c.b]);
                if at + 13 < p.len() {
                    p[at + 13] = 0x01;
                }
            }
            p
        })
        .collect()
}
