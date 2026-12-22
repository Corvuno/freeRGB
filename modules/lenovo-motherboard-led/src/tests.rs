// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

struct RecordingFeature {
    writes: Vec<Vec<u8>>,
}
impl Hid for RecordingFeature {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!("upstream uses feature reports")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

#[test]
fn report_direct_is_byte_exact() {
    use crate::report;
    let [first, second] = report::direct(
        0x12,
        Rgb {
            r: 10,
            g: 20,
            b: 30,
        },
    );
    assert_eq!(&first[..8], &[0xCC, 0x12, 0x01, 0x01, 0x04, 10, 20, 30]);
    assert!(first[8..].iter().all(|b| *b == 0));
    assert_eq!(&second[..3], &[0xCC, 0x28, 0x06]);
    assert_eq!(&second[33..40], &[0x12, 0x01, 0x01, 0x04, 10, 20, 30]);
    assert!(second[3..33].iter().all(|b| *b == 0));
}

#[test]
fn inventory_is_complete() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 1);
}

fn supported_interface() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x17EF,
        pid: 0xC955,
        interface: 0,
        usage_page: 0xFF89,
        usage: 0x00CC,
        product: None,
    }
}

#[test]
fn initialize_frame_shutdown() {
    let mut m = crate::LenovoMotherboardLed::default();
    let mut h = RecordingFeature { writes: Vec::new() };
    let caps = m.initialize(&supported_interface(), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 2);
    assert!(h.writes.is_empty());
    m.frame(
        &[Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 }],
        &mut h,
    )
    .unwrap();
    let sent: Vec<_> = [(0x12, 1, 2, 3), (0x11, 4, 5, 6)]
        .into_iter()
        .flat_map(|(zone, r, g, b)| crate::report::direct(zone, Rgb { r, g, b }))
        .map(|p| p.to_vec())
        .collect();
    assert_eq!(h.writes, sent);
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.writes.len(), 4);
}

#[test]
fn wrong_device_not_supported() {
    let mut i = supported_interface();
    i.usage_page = 0;
    assert!(!crate::table::identify(&i).supported);
}

#[test]
fn frame_size_checked() {
    let mut m = crate::LenovoMotherboardLed::default();
    let mut h = RecordingFeature { writes: Vec::new() };
    let _ = m.initialize(&supported_interface(), &mut h).unwrap();
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 1], &mut h).is_err());
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 2], &mut h).is_ok());
}
