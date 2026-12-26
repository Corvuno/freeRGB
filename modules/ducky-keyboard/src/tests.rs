// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Dev(Vec<Vec<u8>>);

impl Hid for Dev {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.0.push(r.to_vec());
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        Ok(r.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
}

fn info(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x04d9,
        pid,
        interface: 1,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn inventory_has_two_devices() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 2);
    assert!(crate::table::identify(&info(0x0348)).supported);
    assert!(crate::table::identify(&info(0x0356)).supported);
    assert!(!crate::table::identify(&info(0x0999)).supported);
}

#[test]
fn init_sends_the_upstream_handshake() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(0x0348), &mut h).unwrap();
    assert_eq!(h.0.len(), 1);
    assert_eq!(&h.0[0][..3], [0, 0x41, 1]);
}

#[test]
fn frame_sends_start_eight_data_and_end_packets() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(0x0348), &mut h).unwrap();
    h.0.clear();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }; 132], &mut h).unwrap();
    // start + 8 data + end
    assert_eq!(h.0.len(), 10);
    assert_eq!(&h.0[0][1..3], [0x56, 0x81]);
    assert_eq!(&h.0[9][1..3], [0x51, 0x28]);
    // first key's colour is at packet 0 byte 0x19
    assert_eq!(&h.0[1][0x19..0x1c], [1, 2, 3]);
}

#[test]
fn tkl_frame_needs_108_keys() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(0x0356), &mut h).unwrap();
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 132], &mut h).is_err());
    m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 108], &mut h).unwrap();
}
