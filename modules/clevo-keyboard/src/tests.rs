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

fn open(pid: u16, page: u16, usage: u16) -> (Device, Fake, usize) {
    let mut m = Device::default();
    let mut h = Fake::default();
    let mut i = iface(VID, pid, page);
    i.usage = usage;
    let c = m.initialize(&i, &mut h).unwrap();
    assert!(c
        .layout
        .leds
        .iter()
        .all(|l| l.pos.0 < c.layout.width && l.pos.1 < c.layout.height));
    let n = c.layout.leds.len();
    (m, h, n)
}

#[test]
fn ite8291_frame_is_mode_then_six_rows() {
    let (mut m, mut h, n) = open(PID_8291, 0xFF03, 1);
    let mut colors = vec![Rgb::default(); n];
    colors[0] = Rgb { r: 1, g: 2, b: 3 };
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.features.len(), 7);
    assert_eq!(h.features[0], [0x08, 0x02, 0x33, 0, 0x32, 0, 0, 0]);
    assert_eq!(h.features[6], [0x16, 0, 5, 0, 0, 0, 0, 0]);
    assert_eq!(h.written.len(), 6);
    let value = usize::from(layout::ITE8291[0].0);
    let (row, col) = (value / 21, value % 21);
    assert_eq!(h.written[row][2 + col], 3);
    assert_eq!(h.written[row][23 + col], 2);
    assert_eq!(h.written[row][44 + col], 1);
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.written.len(), 6);
}

#[test]
fn ite829x_frame_is_brightness_then_120_leds() {
    let (mut m, mut h, n) = open(PID_829X, 0xFF89, 0xCC);
    let mut colors = vec![Rgb::default(); n];
    colors[1] = Rgb { r: 9, g: 8, b: 7 };
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.features.len(), 121);
    assert_eq!(h.features[0], [0xCC, 0x09, 0x0A, 0, 0, 0]);
    // Row 1 starts at LED id 32.
    assert_eq!(h.features[21][2], 32);
    let value = layout::ITE829X[1].0;
    assert!(h.features.contains(&vec![0xCC, 0x01, value, 9, 8, 7]));
    // The BIOS save command 0x20 is never sent.
    assert!(h.features.iter().all(|p| p[1] != 0x20));
}

#[test]
fn other_interfaces_and_frame_sizes_are_refused() {
    let mut m = Device::default();
    let mut h = Fake::default();
    assert!(m.initialize(&iface(VID, PID_8291, 0xFF89), &mut h).is_err());
    assert!(m.frame(&[], &mut h).is_err());
    assert!(h.features.is_empty());
}
