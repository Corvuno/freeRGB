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
fn frame_is_start_planar_colours_end() {
    let (mut a, mut hid, caps) = open(0);
    assert_eq!(caps.layout.leds.len(), 104);
    a.frame(&[Rgb::new(1, 2, 3); 104], &mut hid).unwrap();
    assert_eq!(hid.writes[0][..2], [0x09, 0x21]);
    assert_eq!(hid.writes[1][..2], [0x09, 0x22]);
    let p = &hid.features[0];
    assert_eq!((p.len(), p[0]), (361, 0x20));
    // Escape has value 90.
    assert_eq!([p[91], p[211], p[331]], [1, 2, 3]);
    assert_eq!(p[1..121].iter().filter(|&&b| b == 1).count(), 104);
}
