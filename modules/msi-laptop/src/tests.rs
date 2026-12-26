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
fn every_device_sends_its_report_form() {
    for d in DETECTORS {
        let (mut m, mut h) = (MsiLaptop::default(), Fake::default());
        let n = m.initialize(&iface(d), &mut h).unwrap().layout.leds.len();
        m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; n], &mut h).unwrap();
        assert!(h.features.iter().all(|r| r.len() == 525));
        if d.pid == 0x114b {
            assert_eq!(
                h.features[0][..8],
                [0, 0x0e, 0, 30.min(n) as u8, 0, 1, 2, 3]
            );
            assert_eq!(h.writes[0][..4], [0, 0x0d, 0, 2]);
        } else {
            assert_eq!(
                h.features[0][1..5],
                [0x0c, 0, if d.pid == 0x1161 { 0x06 } else { 0x66 }, 0]
            );
            assert_eq!(h.features[0][5..9], [ids(d.pid)[0], 1, 2, 3]);
            assert_eq!(h.features[0][5 + 4 * n], 0xff);
        }
    }
}
