// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report;
use freergb_core::Rgb;
use freergb_module_api::probe::Hid as ProbeHid;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError, Zone};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream uses hid_write")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
}

struct Serial(&'static str);
impl ProbeHid for Serial {
    fn serial_string(&mut self) -> Result<Option<String>, ModuleError> {
        Ok(Some(self.0.into()))
    }
    fn product_string(&mut self) -> Result<Option<String>, ModuleError> {
        Ok(None)
    }
    fn feature(&mut self, _: u8, _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
}

fn iface() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x2516,
        pid: 0x1011,
        interface: 0,
        usage_page: 0xFF00,
        usage: 1,
        product: None,
    }
}

#[test]
fn enable_and_count_packets_match_upstream() {
    let e = report::enable_direct();
    assert_eq!(&e[0..6], &[0, 0x80, 0x01, 0x01, 0x02, 0]);
    let c = report::led_count(2, 30);
    assert_eq!(&c[0..7], &[0, 0x80, 0x0D, 0x02, 0x04, 30, 1]);
}

#[test]
fn direct_frame_packet_layout() {
    let colors = vec![Rgb { r: 1, g: 2, b: 3 }; 30];
    let p = report::direct_frame(1, &colors);
    assert_eq!(p.len(), 2);
    assert_eq!(&p[0][0..7], &[0, 0, 0x07, 1, 30, 1, 2]);
    assert_eq!(p[1][1], 0x81);
    assert_eq!(&p[1][2..5], &[1, 2, 3]); // data byte 60 starts colour 20
    assert_eq!(p[1][32], 0);
}

#[test]
fn probe_gates_on_serial_and_initialize_writes_expected_packets() {
    let mut m = crate::CoolerMasterArgb::default();
    let id = m.probe(&iface(), &mut Serial("nope")).unwrap();
    assert!(!id.supported);
    let id = m.probe(&iface(), &mut Serial("A202105291658")).unwrap();
    assert!(id.supported);
    let zones = vec![
        Zone {
            name: "ARGB 1".into(),
            leds: 10,
        },
        Zone {
            name: "ARGB 2".into(),
            leds: 0,
        },
    ];
    let mut h = Rec::default();
    let caps = m
        .initialize_with_zones(&iface(), Some(&zones), &mut h)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), 10);
    assert_eq!(h.writes.len(), 3);
    assert_eq!(h.writes[2][1..5], [0x80, 0x01, 0x01, 0x02]);
    h.writes.clear();
    m.frame(&[Rgb { r: 9, g: 9, b: 9 }; 10], &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }], &mut h).is_err());
}

#[test]
fn unverified_serial_is_refused_without_io() {
    let mut m = crate::CoolerMasterArgb::default();
    let _ = m.probe(&iface(), &mut Serial("nope")).unwrap();
    let zones = vec![Zone {
        name: "ARGB 1".into(),
        leds: 10,
    }];
    let mut h = Rec::default();
    assert!(m
        .initialize_with_zones(&iface(), Some(&zones), &mut h)
        .is_err());
    assert!(h.writes.is_empty());
}

#[test]
fn more_than_48_leds_per_port_is_refused_without_io() {
    let mut m = crate::CoolerMasterArgb::default();
    m.probe(&iface(), &mut Serial("A202105291658")).unwrap();
    let zones = vec![Zone {
        name: "ARGB 1".into(),
        leds: 49,
    }];
    let mut h = Rec::default();
    assert!(m
        .initialize_with_zones(&iface(), Some(&zones), &mut h)
        .is_err());
    assert!(h.writes.is_empty());
    let zones = vec![Zone {
        name: "ARGB 1".into(),
        leds: 48,
    }];
    assert!(m
        .initialize_with_zones(&iface(), Some(&zones), &mut h)
        .is_ok());
}
