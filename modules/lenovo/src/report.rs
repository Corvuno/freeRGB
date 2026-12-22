// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
pub fn legacy_software_mode() -> Vec<u8> {
    let mut p = vec![0; 192];
    p[0] = 0x07;
    p[1] = 0xb2;
    p
}
pub fn gen7_direct_on(pid: u16) -> Vec<u8> {
    let mut p = vec![0; 960];
    p[0] = 0x07;
    p[1] = 0xd0;
    if pid == 0xc197 || pid == 0xc195 {
        p[2] = 2;
        p[3] = 0;
    } else {
        p[2] = 0xc0;
        p[3] = 3;
    }
    p[4] = 1;
    p[5] = 1;
    p
}
pub fn legacy(pid: u16, colors: &[Rgb]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let groups: Vec<(u8, &[u16])> = match pid {
        0xc968 => vec![
            (1, crate::legacy_ids::Y760_KEYBOARD),
            (2, crate::legacy_ids::Y760_LOGO),
            (3, &crate::legacy_ids::Y760_VENTS[..26]),
            (3, &crate::legacy_ids::Y760_VENTS[26..53]),
            (3, &crate::legacy_ids::Y760_VENTS[53..79]),
            (3, &crate::legacy_ids::Y760_VENTS[79..]),
            (4, crate::legacy_ids::Y760_NEON),
        ],
        0xc935 => vec![(1, crate::legacy_ids::Y740_ALL)],
        0xc956 => vec![(1, crate::legacy_ids::Y750_ALL)],
        0xc957 | 0xc967 => vec![(1, crate::legacy_ids::Y760_KEYBOARD)],
        _ => vec![(1, crate::legacy_ids::Y760_KEYBOARD)],
    };
    let mut offset = 0;
    for (zone, ids) in groups {
        for group in ids.chunks(47) {
            let mut p = vec![0; 192];
            p[0] = 0x07;
            p[1] = 0xa0 + zone;
            p[2] = group.len().min(colors.len().saturating_sub(offset)) as u8;
            for (i, id) in group.iter().enumerate() {
                let q = 4 + i * 4;
                p[q] = *id as u8;
                if let Some(c) = colors.get(offset + i) {
                    p[q + 1..q + 4].copy_from_slice(&[c.r, c.g, c.b]);
                }
            }
            out.push(p);
        }
        offset += ids.len();
        if offset >= colors.len() {
            break;
        }
    }
    out
}
/// upstream: LenovoDevices.h legion7_gen7and8_ansi_leds
const GEN7_ANSI_KEYS: [u16; 101] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
    0x11, 0x12, 0x13, 0x14, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21,
    0x22, 0x38, 0x26, 0x27, 0x28, 0x29, 0x40, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a,
    0x4b, 0x4c, 0x4d, 0x4e, 0x4f, 0x50, 0x51, 0x55, 0x6d, 0x6e, 0x58, 0x59, 0x5a, 0x71, 0x72, 0x5b,
    0x5c, 0x5d, 0x5f, 0x77, 0x79, 0x7b, 0x7c, 0x68, 0x6a, 0x82, 0x83, 0x6f, 0x70, 0x87, 0x88, 0x73,
    0x74, 0x75, 0x76, 0x8d, 0x8e, 0x90, 0x92, 0x7f, 0x80, 0x96, 0x97, 0x98, 0x9a, 0x9b, 0x9d, 0xa3,
    0xa5, 0xa7, 0x9c, 0x9f, 0xa1,
];
fn gen7_ids(pid: u16, count: usize) -> Vec<u16> {
    let mut ids: Vec<u16> = (1..=101).collect();
    match pid {
        0xc978 => {
            ids.push(0xdd);
            ids.extend(0xe9..=0xf0);
            ids.extend(0xf5..=0xfe);
        }
        0xc197 => ids.extend(0xe9..=0xfa),
        0xc195 => ids = (1..=24).collect(),
        0xc977 => ids = GEN7_ANSI_KEYS.to_vec(),
        0xc987 => {}
        _ => ids.extend(0xf5..=0xfe),
    }
    ids.truncate(count);
    ids
}
pub fn gen7(pid: u16, colors: &[Rgb]) -> Vec<u8> {
    let mut p = vec![0; 960];
    p[0] = 0x07;
    p[1] = 0xa1;
    p[2] = 0xc0;
    p[3] = 0x03;
    for (i, (id, c)) in gen7_ids(pid, colors.len())
        .into_iter()
        .zip(colors.iter())
        .enumerate()
    {
        let q = 4 + i * 5;
        p[q] = id as u8;
        p[q + 1] = (id >> 8) as u8;
        p[q + 2..q + 5].copy_from_slice(&[c.r, c.g, c.b]);
    }
    p
}
pub fn four_zone(colors: &[Rgb]) -> Vec<u8> {
    let mut p = vec![0; 33];
    p[0] = 0xcc;
    p[1] = 0x16;
    p[2] = 1;
    p[3] = 1;
    p[4] = 1;
    for (i, c) in colors.iter().take(4).enumerate() {
        let q = 5 + i * 3;
        p[q..q + 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    p
}
pub fn m300(c: Rgb) -> Vec<u8> {
    let mut p = vec![0; 0x41];
    p[1] = 0x25;
    p[3] = 1;
    p[4] = 1;
    p[5] = 0x0c;
    p[6] = 3;
    p[7] = 0x64;
    p[9..12].copy_from_slice(&[c.r, c.g, c.b]);
    p[0x40] = p[..0x0c].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    p
}
pub fn k510() -> Vec<u8> {
    vec![]
}
/// upstream: LenovoK500Controller.cpp default_palette
const K500_PALETTE: [u8; 30] = [
    0xff, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00,
    0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00, 0xff, 0xff, 0x00,
];
pub fn k500(colors: &[Rgb]) -> Vec<Vec<u8>> {
    let mut feature = vec![0; 9];
    feature[1] = 0x14;
    feature[3] = 0x5a;
    let mut p = vec![0; 65];
    p[1] = 1;
    p[2] = 0x06;
    p[3] = 2;
    p[4] = 3;
    for (n, c) in colors.iter().enumerate().take(104) {
        if c.r != 0 || c.g != 0 || c.b != 0 {
            let (byte, bit) = crate::k500_matrix::MATRIX[n];
            p[0x31 + byte as usize] |= 1 << bit;
        }
    }
    p[0x11..0x2f].copy_from_slice(&K500_PALETTE);
    let custom = colors
        .iter()
        .copied()
        .find(|c| c.r != 0 || c.g != 0 || c.b != 0)
        .unwrap_or(Rgb { r: 0, g: 0, b: 0 });
    p[0x11..0x14].copy_from_slice(&[custom.r, custom.g, custom.b]);
    vec![feature, p]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_header_is_exact() {
        let p = legacy(0xc956, &[Rgb { r: 1, g: 2, b: 3 }]);
        assert_eq!(&p[0][..8], &[7, 0xa1, 1, 0, 1, 1, 2, 3]);
    }
    #[test]
    fn gen7_header_is_exact() {
        let p = gen7(0xc195, &[Rgb { r: 1, g: 2, b: 3 }]);
        assert_eq!(&p[..9], &[7, 0xa1, 0xc0, 3, 1, 0, 1, 2, 3]);
    }
    #[test]
    fn m300_checksum_is_exact() {
        let p = m300(Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(
            p[0x40],
            p[..0x0c].iter().fold(0u8, |a, b| a.wrapping_add(*b))
        );
    }
}
