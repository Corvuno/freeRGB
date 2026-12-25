// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[test]
fn inventory_is_complete() {
    // upstream: 4 keyboard rows (interface 1, usage page 0x08, usage 0x4B),
    // 2 X20 rows (0xFFFF), 1 X12 row (usage page 0x0008, usage 0x4B).
    assert_eq!(crate::devices_table::DETECTORS.len(), 7);
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.vid == 0x3842));
    let x12 = &crate::devices_table::DETECTORS[6];
    assert_eq!(x12.protocol, "x12");
    assert_eq!(x12.pid, 0x2422);
    assert_eq!(x12.interface, 1);
    assert_eq!(x12.usage_page, 0x0008);
    assert_eq!(x12.usage, 0x4b);
    assert_eq!(
        crate::devices_table::DETECTORS
            .iter()
            .filter(|d| d.protocol == "keyboard")
            .count(),
        4
    );
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &crate::devices_table::DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface as i32,
        usage_page: d.usage_page,
        usage: d.usage,
        product: None,
    }
}

#[derive(Default)]
struct Fake {
    features: Vec<Vec<u8>>,
}
impl Hid for Fake {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

#[test]
fn only_the_keyboards_are_supported() {
    for row in 0..7 {
        let id = crate::table::identify(&info_for(row));
        assert_eq!(id.supported, row < 4 || row == 6, "row {row}");
    }
    let mut other = info_for(0);
    other.interface = 2;
    assert!(!crate::table::identify(&other).supported);
    let mut hid = Fake::default();
    assert!(crate::Evga::default()
        .initialize(&info_for(4), &mut hid)
        .is_err());
    assert!(hid.features.is_empty());
}

#[test]
fn z15_and_z20_frames() {
    for (row, leds, height) in [(1, 108, 6), (2, 132, 9)] {
        let mut m = crate::Evga::default();
        let mut hid = Fake::default();
        let caps = m.initialize(&info_for(row), &mut hid).unwrap();
        assert_eq!((caps.layout.leds.len(), caps.layout.height), (leds, height));
        assert_eq!(caps.zones.iter().map(|z| z.leds).sum::<usize>(), leds);
        assert!(hid.features.is_empty(), "initialize writes nothing");
        m.frame(
            &vec![freergb_core::Rgb { r: 1, g: 2, b: 3 }; leds],
            &mut hid,
        )
        .unwrap();
        let report = &hid.features[0];
        assert_eq!(report.len(), 792);
        assert_eq!(&report[..4], &[6, 0xea, 2, 1]);
        // Escape uses slot 1
        assert_eq!(&report[12..16], &[0xff, 1, 2, 3]);
        let sum = report[8..]
            .iter()
            .fold(report[7], |a, &b| a.wrapping_add(b));
        assert_eq!(sum, 0);
    }
}

#[test]
fn every_key_has_its_own_slot() {
    let slots: std::collections::HashSet<_> = crate::keys::KEYS.iter().map(|k| k.0).collect();
    assert_eq!(slots.len(), crate::keys::KEYS.len());
}

/// An X12 that stores the last static report and returns it on request.
#[derive(Default)]
struct X12 {
    sent: Vec<Vec<u8>>,
    stored: Vec<u8>,
}
impl Hid for X12 {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        if b[2] == 2 && b[3] == 2 {
            self.stored = b.to_vec();
        }
        self.sent.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(self.stored.clone())
    }
}

#[test]
fn x12_writes_static_colours_reads_them_back_and_activates_once() {
    use freergb_core::Rgb;
    let mut m = crate::Evga::default();
    let mut hid = X12::default();
    let caps = m.initialize(&info_for(6), &mut hid).unwrap();
    assert_eq!(caps.layout.leds.len(), 3);
    assert!(hid.sent.is_empty());
    let colors = [1, 2, 3].map(|n| Rgb {
        r: n,
        g: n + 10,
        b: n + 20,
    });
    m.frame(&colors, &mut hid).unwrap();
    // static write, read request, mode
    assert_eq!(hid.sent.len(), 3);
    let p = &hid.sent[0];
    assert_eq!(p.len(), 40);
    assert_eq!(&p[..8], &[7, 0xea, 2, 2, 255, 1, 11, 21]);
    assert_eq!(&p[8..12], &[0; 4], "the unused slot");
    assert_eq!(&p[12..20], &[255, 2, 12, 22, 255, 3, 13, 23]);
    assert_eq!(&p[20..24], &[1; 4]);
    assert_eq!(&hid.sent[1][..4], &[7, 0xea, 1, 2]);
    assert_eq!(&hid.sent[2][..8], &[7, 0xea, 2, 1, 1, 0, 1, 1]);
    m.frame(&colors, &mut hid).unwrap();
    assert_eq!(hid.sent.len(), 3, "unchanged colours are not rewritten");
}
