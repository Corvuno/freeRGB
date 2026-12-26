// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

/// A controller that answers with a status byte, as upstream expects.
struct Fake {
    sent: Vec<Vec<u8>>,
    slept: u64,
    platform: u16,
    crashed: bool,
}

impl Fake {
    fn new(platform: u16) -> Self {
        Self {
            sent: Vec::new(),
            slept: 0,
            platform,
            crashed: false,
        }
    }
}

impl Hid for Fake {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        assert!(ms <= MAX_DELAY_MS);
        self.slept += ms;
        Ok(())
    }
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("this module only uses feature reports")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("this module only uses feature reports")
    }
    fn send_feature(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.sent.push(p.to_vec());
        Ok(p.len())
    }
    fn get_feature(&mut self, _: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        let mut a = vec![0; len];
        let request = self.sent.last().unwrap();
        if self.crashed {
            return Ok(a);
        }
        a[1] = 0x03;
        if request[2] == CMD_REPORT {
            let [hi, lo] = self.platform.to_be_bytes();
            a[4..7].copy_from_slice(&[hi, lo, 9]);
        }
        Ok(a)
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

const RED: Rgb = Rgb { r: 1, g: 2, b: 3 };

#[test]
fn reports_are_byte_exact() {
    assert_eq!(
        &animation_report(ANIM_FINISH_PLAY)[..10],
        &[0, 3, 0x21, 0, 3, 0xFF, 0xFF, 0, 0, 0]
    );
    assert_eq!(&select_report(0x12)[..8], &[0, 3, 0x23, 1, 0, 1, 0x12, 0]);
    assert_eq!(
        &color_report(RED)[..12],
        &[0, 3, 0x24, 0, 7, 0xD0, 0, 0xFA, 1, 2, 3, 0]
    );
    assert_eq!(
        &dim_report(&[0, 1])[0][..9],
        &[0, 3, 0x26, 0, 0, 2, 0, 1, 0]
    );
}

#[test]
fn zones_follow_the_platform() {
    let c = Device::default()
        .initialize(&iface(0x0550), &mut Fake::new(0x0E07))
        .unwrap();
    assert_eq!(c.layout.leds.len(), 4);
    assert_eq!(c.layout.leds[3].name, "Numpad");
    let mut h = Fake::new(0x1234);
    let c = Device::default()
        .initialize(&iface(0x0551), &mut h)
        .unwrap();
    assert_eq!(c.layout.leds.len(), 9);
}

#[test]
fn a_frame_plays_without_saving_and_stays_within_the_call_budget() {
    let mut m = Device::default();
    let mut h = Fake::new(0x0A01);
    m.initialize(&iface(0x0550), &mut h).unwrap();
    h.sent.clear();
    let colors = [RED; 16];
    let mut calls = 0;
    loop {
        h.slept = 0;
        let before = h.sent.len();
        m.frame(&colors, &mut h).unwrap();
        assert!(h.slept <= BUDGET_MS);
        if h.sent.len() == before {
            break;
        }
        calls += 1;
    }
    assert!(calls > 1);
    assert_eq!(h.sent.len(), 2 + 16 * 2);
    assert_eq!(h.sent[0], animation_report(ANIM_NEW));
    assert_eq!(h.sent[33], animation_report(ANIM_FINISH_PLAY));
    assert!(h.sent.iter().all(|r| !(r[2] == CMD_USER_ANIM && r[4] == 2)));
}

#[test]
fn a_crashed_controller_is_reported() {
    let mut m = Device::default();
    let mut h = Fake::new(0x0E03);
    m.initialize(&iface(0x0550), &mut h).unwrap();
    h.crashed = true;
    assert!(m.frame(&[RED; 4], &mut h).is_err());
    assert!(m.initialize(&iface(0x0550), &mut h).is_err());
}
