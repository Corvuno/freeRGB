// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Dev(Vec<Vec<u8>>);

impl Hid for Dev {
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
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
}

fn info(vid: u16, pid: u16, interface: i32, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface,
        usage_page,
        usage,
        product: None,
    }
}

#[test]
fn inventory_has_four_rows_for_three_devices() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 4);
    assert!(crate::table::identify(&info(0x0951, 0x1705, 0, 0, 0)).supported);
    assert!(crate::table::identify(&info(0x03f0, 0x0f8d, 1, 0xff90, 0xff00)).supported);
    assert!(crate::table::identify(&info(0x0951, 0x1741, 1, 0xff90, 0xff00)).supported);
    assert!(crate::table::identify(&info(0x0951, 0x1741, 0, 0x0c, 0x01)).supported);
    assert!(!crate::table::identify(&info(0x0951, 0x1705, 1, 0, 0)).supported);
}

#[test]
fn fury_ultra_has_twenty_leds_and_valid_layout() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    let caps = m
        .initialize(&info(0x0951, 0x1705, 0, 0, 0), &mut h)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), 20);
    let layout = freergb_core::LedLayout {
        width: caps.layout.width,
        height: caps.layout.height,
        leds: caps.layout.leds.clone(),
    };
    assert!(layout.validate().is_ok());
}

#[test]
fn frame_sends_three_reports_in_order() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(0x0951, 0x1705, 0, 0, 0), &mut h)
        .unwrap();
    m.frame(&[Rgb { r: 5, g: 6, b: 7 }; 20], &mut h).unwrap();
    assert_eq!(h.0.len(), 3);
    assert_eq!(h.0[0][2], 0xF2);
    assert_eq!(&h.0[1][1..5], [0x81, 5, 6, 7]);
}

#[test]
fn pulsefire_xl_frame_takes_two_leds() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    m.initialize(&info(0x0951, 0x1741, 0, 0x0c, 0x01), &mut h)
        .unwrap();
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 20], &mut h).is_err());
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }; 2], &mut h).unwrap();
    assert_eq!(h.0.len(), 3);
}
