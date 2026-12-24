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
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.0.push(r.to_vec());
        Ok(r.len())
    }
    fn get_feature(&mut self, _: &[u8], n: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![0; n])
    }
}

fn info(interface: i32) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x05ac,
        pid: 0x024f,
        interface,
        usage_page: 0xff13,
        usage: 0x0001,
        product: None,
    }
}

#[test]
fn inventory_matches_upstream() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 2);
    assert!(crate::table::identify(&info(3)).supported);
    assert!(crate::table::identify(&info(2)).supported);
    assert!(!crate::table::identify(&info(1)).supported);
}

#[test]
fn vk99_pro_frame_sends_init_seven_packets_terminate() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    let caps = m.initialize(&info(3), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 98);
    h.0.clear();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }; 98], &mut h).unwrap();
    // init + 7 colour packets + terminate zero + terminate
    assert_eq!(h.0.len(), 10);
    assert_eq!(&h.0[0][1..3], [0x04, 0x20]);
    assert_eq!(&h.0[1][1..5], [0x01, 1, 2, 3]);
    assert_eq!(&h.0[9][1..3], [0x04, 0x02]);
}

#[test]
fn vk99_needs_102_colours() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(2), &mut h).unwrap();
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 98], &mut h).is_err());
    m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 102], &mut h).unwrap();
}
