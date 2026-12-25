// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;
use freergb_module_api::sdk::Module;

#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
}
impl Hid for Fake {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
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
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

fn iface(d: &table::Detector) -> InterfaceInfo {
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface.max(0),
        usage_page: d.usage_page,
        usage: d.usage,
        product: None,
    }
}

fn open(n: usize) -> (A, Fake, Capabilities) {
    let (mut a, mut hid) = (A::default(), Fake::default());
    let caps = a
        .initialize(&iface(&table::DETECTORS[n]), &mut hid)
        .unwrap();
    (a, hid, caps)
}

#[test]
fn other_interfaces_and_wrong_frames_are_refused() {
    let mut i = iface(&table::DETECTORS[0]);
    i.usage_page = 1;
    i.usage = 6;
    assert!(!table::identify(&i).supported);
    let (mut a, mut hid, caps) = open(0);
    let short = vec![Rgb::new(1, 2, 3); caps.layout.leds.len() - 1];
    assert!(a.frame(&short, &mut hid).is_err());
    assert!(hid.writes.is_empty());
}

#[test]
fn keyboard_frame_is_nine_reports_with_flags_1_2_3() {
    let (mut a, mut hid, caps) = open(0);
    assert_eq!(caps.layout.leds.len(), 113);
    let colors: Vec<_> = (0..113u8).map(|n| Rgb::new(n, 2, 3)).collect();
    a.frame(&colors, &mut hid).unwrap();
    assert!(hid.features.is_empty());
    assert_eq!(hid.writes.len(), 9);
    assert_eq!(
        hid.writes[0][..13],
        [0, 0x14, 0x2c, 0x0b, 0, 0xff, 0x64, 0, 1, 0, 0, 2, 3]
    );
    assert_eq!(hid.writes[1][8..11], [2, 126, 14]);
    // Last report: one key, the rest still from the eighth report.
    assert_eq!(hid.writes[8][8..13], [3, 151, 112, 2, 3]);
    assert_eq!(hid.writes[8][13..], hid.writes[7][13..]);
}

#[test]
fn mouse_selects_direct_mode_and_writes_each_zone() {
    let (mut a, mut hid, caps) = open(1);
    assert_eq!(caps.zones.len(), 3);
    assert_eq!(hid.features[0], [0, 0xc4, 0x0f, 0, 0x77, 1, 1, 0, 0]);
    hid.features.clear();
    a.frame(&[Rgb::new(9, 8, 7); 3], &mut hid).unwrap();
    assert_eq!(hid.features.len(), 12);
    assert_eq!(hid.features[5], [0, 0xc4, 0x0f, 0, 0x58, 0, 8, 0, 0]);
    assert_eq!(hid.features[11], [0, 0xc4, 0x0f, 0, 0xe7, 0, 0xff, 0, 0]);
}
