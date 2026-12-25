// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
}

impl Hid for Fake {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(p.to_vec());
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.replies.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(p.to_vec());
        Ok(p.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn iface(d: &Detector) -> InterfaceInfo {
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface.unwrap_or(0),
        usage_page: d.usage_page.unwrap_or(0),
        usage: d.usage.unwrap_or(0),
        product: None,
    }
}

#[test]
fn matching_rejects_other_ids() {
    for d in DETECTORS {
        assert!(identify(&iface(d)).supported);
        let mut other = iface(d);
        other.vid ^= 0xffff;
        assert!(!identify(&other).supported);
    }
}

#[test]
fn reads_the_led_count_and_sends_merged_ranges() {
    let (mut m, mut h) = (Robobloq::default(), Fake::default());
    let mut reply = vec![0u8; 64];
    reply[3] = 2;
    reply[11] = 40;
    h.replies.push_back(reply);
    let c = m.initialize(&iface(&DETECTORS[0]), &mut h).unwrap();
    assert_eq!(c.layout.leds.len(), 40);
    assert_eq!(h.writes[0][..8], [0, 0x52, 0x42, 6, 2, 0x82, 0x1e, 0]);
    h.writes.clear();
    m.frame(&[Rgb { r: 10, g: 0, b: 0 }; 40], &mut h).unwrap();
    // 34 ranges of five bytes plus seven bytes of framing fill three reports.
    assert_eq!(h.writes.len(), 3);
    assert_eq!(h.writes[0][..7], [0, 0x53, 0x43, 0, 177, 4, 0x80]);
}

#[test]
fn merging_keeps_distinct_colours_apart() {
    let a = Rgb { r: 200, g: 0, b: 0 };
    let b = Rgb { r: 0, g: 0, b: 200 };
    assert_eq!(merge(&[a, a, b, b], 2), [1, 200, 0, 0, 2, 3, 0, 0, 200, 4]);
}

#[test]
fn a_silent_strip_is_refused() {
    let (mut m, mut h) = (Robobloq::default(), Fake::default());
    assert!(m.initialize(&iface(&DETECTORS[0]), &mut h).is_err());
}
