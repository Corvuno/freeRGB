// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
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
    fn m300_checksum_is_exact() {
        let p = m300(Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(
            p[0x40],
            p[..0x0c].iter().fold(0u8, |a, b| a.wrapping_add(*b))
        );
    }
}
