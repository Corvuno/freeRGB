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
fn both_models_send_the_real_count_and_zero_filled_places() {
    for (n, count, reports) in [(0, 107, 27), (1, 106, 27)] {
        let (mut a, mut hid, caps) = open(n);
        assert_eq!(caps.layout.leds.len(), count);
        a.frame(&vec![Rgb::new(1, 2, 3); count], &mut hid).unwrap();
        assert_eq!(hid.features[0][1..5], [0x05, 0x01, 0x51, 0x00]);
        assert_eq!(hid.features[1][1..5], [0x0e, count as u8, 0x00, 0x01]);
        // initialize, commit, then the colour reports
        assert_eq!(hid.writes.len(), 2 + reports);
        let last = &hid.writes[1 + reports];
        assert_eq!(last[4], reports as u8);
        assert_eq!(last[50..60], [0, 0x81, 0, 0xa5, 0, 0x0a, 0, 0, 0, 0]);
    }
}

#[test]
fn key_places_match_upstream_offsets() {
    let (mut a, mut hid, _) = open(0);
    a.frame(&[Rgb::new(1, 2, 3); 107], &mut hid).unwrap();
    let p = &hid.writes[2];
    assert_eq!(
        p[..19],
        [0, 0x0e, 1, 0, 1, 0xb0, 0x81, 0, 0xa5, 0, 0x0a, 1, 2, 3, 0, 0, 0, 0, 1]
    );
    assert_eq!([p[0x14], p[0x23], p[0x32]], [0x98, 0x90, 0x88]);
    assert_eq!([p[0x21], p[0x30], p[0x3f]], [1, 1, 1]);
}
