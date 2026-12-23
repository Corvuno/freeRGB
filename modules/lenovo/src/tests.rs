// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[test]
fn inventory_is_complete() {
    // upstream: 24 detector rows (8 four-zone, k500, k510, m300, 5 legacy, 8 gen7)
    assert_eq!(crate::devices_table::DETECTORS.len(), 24);
}

fn info_for(pid: u16) -> InterfaceInfo {
    let d = crate::devices_table::DETECTORS
        .iter()
        .find(|d| d.pid == pid)
        .unwrap();
    crate::table::catalog_interface(d)
}

#[derive(Default)]
struct Fake {
    features: Vec<Vec<u8>>,
    writes: Vec<Vec<u8>>,
    /// Byte 4 of every feature report read back.
    answer: u8,
}
impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        let mut reply = vec![0; len];
        reply[4] = self.answer;
        Ok(reply)
    }
}

#[test]
fn every_row_but_the_k510_is_supported_on_its_interface() {
    for d in crate::devices_table::DETECTORS {
        let id = crate::table::identify(&crate::table::catalog_interface(d));
        assert_eq!(id.supported, d.pid != 0x619a, "{}", d.name);
    }
    let mut other = info_for(0xc968);
    other.usage = 0x01;
    assert!(!crate::table::identify(&other).supported);
}

fn colors(count: usize) -> Vec<Rgb> {
    vec![Rgb { r: 1, g: 2, b: 3 }; count]
}

#[test]
fn legacy_keyboard_reads_its_layout_and_batches_by_zone_id() {
    let mut m = crate::Lenovo::default();
    let mut h = Fake {
        answer: 41,
        ..Fake::default()
    };
    // Y760 Japan: 149 keys, 13 logo, 106 vents, 99 neon.
    let caps = m.initialize(&info_for(0xc968), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 367);
    assert_eq!(&h.features[0][..2], &[7, 0xb2]);
    assert_eq!(&h.features[1][..2], &[7, 0x07]);
    h.features.clear();
    m.frame(&colors(367), &mut h).unwrap();
    let headers: Vec<_> = h.features.iter().map(|p| (p[1], p[2])).collect();
    assert_eq!(
        headers,
        [
            (0xa1, 47),
            (0xa1, 47),
            (0xa1, 47),
            (0xa1, 8),
            (0xa2, 13),
            (0xa3, 47),
            (0xa3, 47),
            (0xa3, 12),
            (0xa4, 47),
            (0xa4, 47),
            (0xa4, 5)
        ]
    );
    h.features.clear();
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(&h.features[0][..2], &[7, 0xb1]);
}

#[test]
fn gen7_and_gen10_packets() {
    let mut m = crate::Lenovo::default();
    let mut h = Fake {
        answer: 3,
        ..Fake::default()
    };
    let caps = m.initialize(&info_for(0xc978), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 120);
    assert_eq!(&h.features[0][..5], &[7, 0xca, 0xc0, 3, 0]);
    assert_eq!(&h.features[1][..6], &[7, 0xd0, 0xc0, 3, 1, 3]);
    h.features.clear();
    m.frame(&colors(120), &mut h).unwrap();
    assert_eq!(h.features.len(), 1);
    assert_eq!(&h.features[0][..10], &[7, 0xa1, 0xc0, 3, 1, 0, 1, 2, 3, 2]);
    // The logo keeps its zone id in the second byte.
    assert_eq!(&h.features[0][4 + 111 * 5..][..2], &[0xdd, 5]);

    let caps = m.initialize(&info_for(0xc195), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 24);
    h.features.clear();
    m.frame(&colors(24), &mut h).unwrap();
    assert_eq!(&h.features[0][..6], &[7, 0xd0, 2, 0, 1, 3]);
    assert_eq!(&h.features[1][..6], &[7, 0xa1, 120, 0, 1, 0]);
    // Nothing is ever saved to the keyboard.
    assert!(h.features.iter().all(|p| p[1] != 0xcb));
}

#[test]
fn four_zone_m300_k500_packets_are_byte_exact() {
    // upstream: Lenovo4ZoneUSBController.cpp static mode frame
    assert_eq!(
        &crate::report::four_zone(&[Rgb { r: 1, g: 2, b: 3 }; 4])[..8],
        &[0xCC, 0x16, 1, 1, 1, 1, 2, 3]
    );
    // upstream: LenovoM300Controller.cpp static frame with checksum
    let m = crate::report::m300(Rgb { r: 1, g: 2, b: 3 });
    assert_eq!(&m[..8], &[0, 0x25, 0, 1, 1, 0x0c, 3, 0x64]);
    assert_eq!(&m[9..12], &[1, 2, 3]);
    // upstream: LenovoK500Controller.cpp 9-byte setup feature
    let k = crate::report::k500(&[Rgb { r: 1, g: 2, b: 3 }]);
    assert_eq!(&k[0][..5], &[0, 0x14, 0, 0x5a, 0]);
}

#[test]
fn the_k510_fails_initialize_without_io() {
    let mut m = crate::Lenovo::default();
    let mut h = Fake::default();
    assert!(m.initialize(&info_for(0x619a), &mut h).is_err());
    assert!(h.features.is_empty() && h.writes.is_empty());
}

#[test]
fn k500_matrix_and_layouts_are_valid() {
    // upstream: LenovoK500Controller.cpp k500_matrix has 104 (byte,bit) pairs
    assert_eq!(crate::k500_matrix::MATRIX.len(), 104);
    for d in crate::devices_table::DETECTORS {
        if d.pid == 0x619a {
            continue;
        }
        let mut m = crate::Lenovo::default();
        let mut h = Fake::default();
        let caps = m.initialize(&info_for(d.pid), &mut h).unwrap();
        assert!(!caps.layout.leds.is_empty());
        for led in &caps.layout.leds {
            assert!(led.pos.0 < caps.layout.width && led.pos.1 < caps.layout.height);
        }
        m.frame(&colors(caps.layout.leds.len()), &mut h).unwrap();
    }
}
