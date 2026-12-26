// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

#[derive(Default)]
struct Fake {
    written: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
    delays: Vec<u64>,
}
impl Hid for Fake {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        self.delays.push(ms);
        Ok(())
    }
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.written.push(p.to_vec());
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("this module never reads")
    }
    fn send_feature(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(p.to_vec());
        Ok(p.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("this module never reads")
    }
}

fn iface(vid: u16, pid: u16, usage_page: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface: 0,
        usage_page,
        usage: 0,
        product: None,
    }
}

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

#[test]
fn color_report_is_byte_exact() {
    let p = color_report(0x01, Rgb { r: 1, g: 2, b: 3 });
    assert_eq!(
        &p[..14],
        &[0, 0x92, 0x37, 0x0a, 0, 0x51, 0x87, 0xd0, 0x04, 0x01, 1, 2, 3, 0x64]
    );
    // 110 ^ 51 ^ 87 ^ d0 ^ 04 ^ 01 ^ 01 ^ 02 ^ 03 ^ 64
    let checksum = [0x51, 0x87, 0xd0, 0x04, 0x01, 1, 2, 3, 0x64]
        .iter()
        .fold(110u8, |s, b| s ^ b);
    assert_eq!(p[14], checksum);
    assert!(p[15..].iter().all(|&b| b == 0xFF));
}

#[test]
fn initialize_and_frames_follow_upstream() {
    let mut m = Device::default();
    let mut h = Fake::default();
    let c = m.initialize(&iface(VID, PID, 0xFFDA), &mut h).unwrap();
    assert_eq!(c.layout.leds.len(), 3);
    assert_eq!(h.written, init_reports().map(|r| r.to_vec()));
    h.written.clear();
    m.frame(&[RED; 3], &mut h).unwrap();
    m.frame(&[RED; 3], &mut h).unwrap();
    assert_eq!(h.written, vec![color_report(ALL, RED).to_vec()]);
    h.written.clear();
    m.frame(&[RED, BLUE, RED], &mut h).unwrap();
    let ids: Vec<u8> = h.written.iter().map(|p| p[9]).collect();
    assert_eq!(ids, [1, 2, 8]);
    assert!(h.delays.iter().all(|&d| d == 50));
}

#[test]
fn wrong_device_and_frame_size_are_refused() {
    let mut m = Device::default();
    let mut h = Fake::default();
    assert!(m.initialize(&iface(VID, 0x100E, 0xFFDA), &mut h).is_err());
    assert!(m.initialize(&iface(VID, PID, 0x0C), &mut h).is_err());
    assert!(m.frame(&[RED; 3], &mut h).is_err());
    assert!(h.written.is_empty());
}
