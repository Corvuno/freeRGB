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
fn enables_direct_mode_once_and_sends_three_reports() {
    let (mut m, mut h) = (LgMonitor::default(), Fake::default());
    m.initialize(&iface(&DETECTORS[0]), &mut h).unwrap();
    let colors = [Rgb { r: 1, g: 2, b: 3 }; 48];
    m.frame(&colors, &mut h).unwrap();
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.writes.len(), 2 + 3 + 3);
    assert_eq!(
        h.writes[0][..11],
        [0, 0x53, 0x43, 0xcf, 2, 2, 1, 0, 0xde, 0x45, 0x44]
    );
    assert_eq!(
        h.writes[1][..11],
        [0, 0x53, 0x43, 0xca, 2, 2, 3, 8, 0xd1, 0x45, 0x44]
    );
    assert_eq!(h.writes[2][1..10], [0x53, 0x43, 0xc1, 2, 0x91, 0, 1, 2, 3]);
    // XOR of the header only: 48 equal colours cancel out.
    assert_eq!(h.writes[4][1 + 22..1 + 25], [0x42, 0x45, 0x44]);
}
