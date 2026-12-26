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
fn selects_custom_mode_then_sends_colours() {
    let (mut m, mut h) = (RedsquareKeyrox::default(), Fake::default());
    let n = m
        .initialize(&iface(&DETECTORS[0]), &mut h)
        .unwrap()
        .layout
        .leds
        .len();
    assert_eq!(n, 87);
    assert_eq!(h.features[0][..10], [0, 0, 0, 0, 0, 1, 0, 4, 0, 12]);
    m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; n], &mut h).unwrap();
    assert_eq!(h.features[1].len(), 521);
    assert_eq!(h.features[1][5..13], [0xb0, 1, 7, 0, 1, 2, 3, 0xff]);
}
