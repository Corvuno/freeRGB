// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

/// A headset with two zones; the fixed colour is effect 1 in both.
#[derive(Default)]
struct Fake {
    sent: Vec<Vec<u8>>,
    answers: Vec<Vec<u8>>,
    without_feature: bool,
}
impl Hid for Fake {
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.sent.push(p.to_vec());
        let mut a = p[..4].to_vec();
        a.resize(20, 0);
        match (p[2], p[3] & 0xf0) {
            (0, _) if !self.without_feature => a[4] = 4,
            (4, GET_INFO) => a[4] = 2,
            (4, GET_ZONE_INFO) => a[7] = 3,
            // effect 0 is "off" (id 0), effect 1 the fixed colour
            (4, GET_EFFECT_INFO) => a[7] = p[5],
            _ => {}
        }
        // an unrelated report arrives first
        self.answers.push(vec![0x11, 0xff, 0x08, 0x00, 0, 0]);
        self.answers.push(a);
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(if self.answers.is_empty() {
            Vec::new()
        } else {
            self.answers.remove(0)
        })
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface: 3,
        usage_page: 0xff43,
        usage: 0x0202,
        product: None,
    }
}

#[test]
fn only_the_lighting_interface_is_claimed() {
    let m = Headset::default();
    for &(pid, _) in DEVICES {
        assert!(m.identify(&iface(pid)).supported);
        let mut other = iface(pid);
        other.usage = 1;
        assert!(!m.identify(&other).supported);
    }
    assert!(!m.identify(&iface(0x0a5b)).supported, "G933 stays out");
}

#[test]
fn discovers_claims_paints_and_releases() {
    let mut m = Headset::default();
    let mut h = Fake::default();
    let c = m.initialize(&iface(0x0a87), &mut h).unwrap();
    assert_eq!(c.layout.leds.len(), 2);
    assert_eq!(h.sent[0][..6], [0x11, 0xff, 0, 0x07, 0x80, 0x70]);
    assert_eq!(h.sent.last().unwrap()[..6], [0x11, 0xff, 4, 0x87, 1, 1]);
    h.sent.clear();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }, Rgb::default()], &mut h)
        .unwrap();
    assert_eq!(
        h.sent[0],
        [0x11, 0xff, 4, 0x37, 0, 1, 1, 2, 3, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    // black carries no colour marker, and nothing is ever saved (byte 16)
    assert_eq!(h.sent[1][..10], [0x11, 0xff, 4, 0x37, 1, 1, 0, 0, 0, 0]);
    assert!(h.sent.iter().all(|p| p[16] == 0));
    h.sent.clear();
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.sent, [request(4, SET_SW_CONTROL, &[0, 0]).to_vec()]);
}

#[test]
fn a_headset_without_the_feature_is_left_alone() {
    let mut h = Fake {
        without_feature: true,
        ..Default::default()
    };
    assert!(Headset::default()
        .initialize(&iface(0x0a5c), &mut h)
        .is_err());
    assert_eq!(h.sent.len(), 1);
}
