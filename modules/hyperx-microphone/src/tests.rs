// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct RecordingFeature {
    features: Vec<Vec<u8>>,
}

impl Hid for RecordingFeature {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream uses hid_send_feature_report for this device")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads are ported")
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads are ported")
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: if pid == 0x171F { 0x0951 } else { 0x03F0 },
        pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn direct_and_apply_bytes_match_upstream() {
    let d = report::direct(Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 });
    assert_eq!(d.len(), 65);
    assert_eq!(&d[0..10], &[0, 0x81, 1, 2, 3, 0x81, 4, 5, 6, 0]);
    assert!(d[10..].iter().all(|&b| b == 0));
    let a = report::apply();
    assert_eq!(&a[0..10], &[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 0, 1]);
}

#[test]
fn frame_sends_direct_then_apply() {
    let mut m = crate::HyperXMicrophone::default();
    let mut h = RecordingFeature::default();
    let caps = m.initialize(&iface(0x171F), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 2);
    assert!(h.features.is_empty());
    m.frame(
        &[Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 }],
        &mut h,
    )
    .unwrap();
    assert_eq!(h.features.len(), 2);
    assert_eq!(
        h.features[0],
        report::direct(Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 }).to_vec()
    );
    assert_eq!(h.features[1], report::apply().to_vec());
    assert!(m.frame(&[Rgb { r: 1, g: 2, b: 3 }], &mut h).is_err());
}

#[test]
fn all_eight_upstream_rows_are_supported_and_others_are_not() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 8);
    for d in crate::devices_table::DETECTORS {
        let i = InterfaceInfo {
            vid: d.vid,
            pid: d.pid,
            interface: 0,
            usage_page: 0xFF90,
            usage: 0,
            product: None,
        };
        assert!(crate::table::identify(&i).supported);
    }
    let mut wrong = iface(0x171F);
    wrong.interface = 1;
    assert!(!crate::table::identify(&wrong).supported);
}
