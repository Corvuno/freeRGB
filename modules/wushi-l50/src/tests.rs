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
fn report_bytes_with_and_without_report_id() {
    let colors = [1u8, 2, 3, 4].map(|n| Rgb {
        r: n,
        g: n + 10,
        b: n + 20,
    });
    let linux = report(&colors, false);
    assert_eq!(&linux[..10], [0x16, 1, 1, 2, 1, 11, 21, 2, 12, 22]);
    assert_eq!(linux[13..20], [4, 14, 24, 0, 0, 0, 0]);
    let windows = report(&colors, true);
    assert_eq!(windows[0], 0xcc);
    assert_eq!(windows[1..20], linux[..19]);
    let (mut m, mut h) = (WushiL50::default(), Fake::default());
    m.initialize(&iface(&DETECTORS[0]), &mut h).unwrap();
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.features.len(), 1);
    assert!(h.writes.is_empty());
}
