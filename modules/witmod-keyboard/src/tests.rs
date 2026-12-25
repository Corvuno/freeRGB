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
fn model_reply_selects_the_layout() {
    for (name, count) in [(&b"GK8110"[..], TKL.len()), (b"GK8120", FULL.len())] {
        let (mut m, mut h) = (WitmodKeyboard::default(), Fake::default());
        let mut reply = vec![0x01, 0x0d];
        reply.extend_from_slice(name);
        h.replies.push_back(reply);
        let c = m.initialize(&iface(&DETECTORS[0]), &mut h).unwrap();
        assert_eq!(c.layout.leds.len(), count);
        h.writes.clear();
        m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; count], &mut h)
            .unwrap();
        assert_eq!(h.writes.len(), 8);
        assert_eq!(h.writes[0][..9], [1, 15, 0, 0, 0, 0x36, 1, 2, 3]);
        assert_eq!(h.writes[7][..6], [1, 15, 0, 0, 7, 0x12]);
    }
}

#[test]
fn an_unchanged_frame_is_sent_only_once() {
    let (mut m, mut h) = (WitmodKeyboard::default(), Fake::default());
    let n = m
        .initialize(&iface(&DETECTORS[0]), &mut h)
        .unwrap()
        .layout
        .leds
        .len();
    let sent = |h: &Fake| h.writes.len() + h.features.len();
    let red = vec![Rgb { r: 9, g: 0, b: 0 }; n];
    m.frame(&red, &mut h).unwrap();
    let first = sent(&h);
    m.frame(&red, &mut h).unwrap();
    assert_eq!(sent(&h), first);
    m.frame(&vec![Rgb { r: 0, g: 9, b: 0 }; n], &mut h).unwrap();
    assert!(sent(&h) > first);
}
