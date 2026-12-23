// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
}
impl Fake {}
impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![0; len])
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

#[test]
fn inventory_is_complete() {
    // upstream: 9 USB-HID detector rows; the branch version listed 18 (duplicated)
    // and skipped the IPU/usage-page qualifications.
    assert_eq!(crate::devices_table::DETECTORS.len(), 9);
    // ENE (0x0CF2) UniHubs + Strimer, Nuvoton (0x0416) GA II
    assert_eq!(
        crate::devices_table::DETECTORS
            .iter()
            .filter(|d| d.vid == 0x0cf2)
            .count(),
        7
    );
    assert_eq!(
        crate::devices_table::DETECTORS
            .iter()
            .filter(|d| d.vid == 0x0416)
            .count(),
        2
    );
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &crate::devices_table::DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface as i32,
        usage_page: d.usage_page,
        usage: d.usage,
        product: None,
    }
}

fn is_trinity(row: usize) -> bool {
    crate::devices_table::DETECTORS[row].handler == "DetectLianLiGAIITrinity"
}

#[test]
fn only_the_ported_rows_are_supported() {
    let mut trinity_rows = 0;
    for row in 0..crate::devices_table::DETECTORS.len() {
        let id = crate::table::identify(&info_for(row));
        if is_trinity(row) {
            trinity_rows += 1;
            assert!(id.supported, "trinity row {row} must be supported");
        } else if crate::unihub::Hub::of(&info_for(row)).is_some()
            || crate::strimer::matches(&info_for(row))
        {
            assert!(id.supported, "hub row {row} must be supported");
        } else {
            assert!(!id.supported, "row {row} must not claim support");
            assert!(id.reason.as_deref().unwrap().contains("not ported"));
        }
    }
    assert_eq!(trinity_rows, 2);
}

#[test]
fn wrong_interface_is_not_supported() {
    let row = (0..crate::devices_table::DETECTORS.len())
        .find(|r| is_trinity(*r))
        .unwrap();
    let mut i = info_for(row);
    i.interface = 1; // upstream registers interface 2 for the Trinity rows
    assert!(!crate::table::identify(&i).supported);
}

#[test]
fn trinity_firmware_query_then_two_reads_then_static_frame() {
    let row = (0..crate::devices_table::DETECTORS.len())
        .find(|r| is_trinity(*r))
        .unwrap();
    let mut m = crate::LianLi::default();
    let mut h = Fake::default();
    let caps = m.initialize(&info_for(row), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 2);
    assert_eq!(h.writes.len(), 1);
    let q = &h.writes[0];
    assert_eq!(q.len(), 64);
    assert_eq!((q[0], q[1]), (0x01, 0x86));
    assert!(q[2..].iter().all(|b| *b == 0));

    let inner = freergb_core::Rgb { r: 1, g: 2, b: 3 };
    let outer = freergb_core::Rgb { r: 4, g: 5, b: 6 };
    m.frame(&[inner, outer], &mut h).unwrap();
    let w = &h.writes[1];
    assert_eq!(w.len(), 64);
    assert_eq!(&w[..9], &[0x01, 0x83, 0, 0, 0, 0x13, 0x02, 0x03, 0x02]);
    assert_eq!(&w[0x0A..0x0D], &[1, 2, 3]);
    assert_eq!(&w[0x0D..0x10], &[4, 5, 6]);
    assert!(w[0x10..].iter().all(|b| *b == 0));
}

#[test]
fn trinity_frame_needs_two_colours_and_init_first() {
    let row = (0..crate::devices_table::DETECTORS.len())
        .find(|r| is_trinity(*r))
        .unwrap();
    let mut m = crate::LianLi::default();
    let mut h = Fake::default();
    assert!(m.frame(&[], &mut h).is_err());
    m.initialize(&info_for(row), &mut h).unwrap();
    let c = freergb_core::Rgb { r: 0, g: 0, b: 0 };
    assert!(m.frame(&[c], &mut h).is_err());
}

#[test]
fn unsupported_initialize_fails_without_io() {
    let mut m = crate::LianLi::default();
    let mut h = Fake::default();
    assert!(m.initialize(&info_for(0), &mut h).is_err());
    assert!(h.writes.is_empty() && h.features.is_empty());
}

fn hub_info(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x0cf2,
        pid,
        interface: 1,
        usage_page: 0xff72,
        usage: 0xa1,
        product: None,
    }
}

#[test]
fn al_hub_sends_fan_and_edge_leds_of_each_channel() {
    let mut m = crate::LianLi::default();
    let mut h = Fake::default();
    let zones = [freergb_module_api::Zone {
        name: "Channel 1".into(),
        leds: 40,
    }];
    let caps = m
        .initialize_with_zones(&hub_info(0xa101), Some(&zones), &mut h)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), 40);
    assert!(h.writes.is_empty());
    let white = freergb_core::Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    m.frame(&[white; 40], &mut h).unwrap();
    assert_eq!(h.writes.len(), 6);
    assert_eq!(&h.writes[0][..5], &[0xe0, 0x10, 0x40, 1, 2]);
    assert_eq!(&h.writes[1][..5], &[0xe0, 0x30, 153, 153, 153]);
    assert_eq!(&h.writes[2][..6], &[0xe0, 0x10, 1, 2, 0, 0]);
    assert_eq!(&h.writes[4][..2], &[0xe0, 0x31]);
    // 16 fan LEDs and 24 edge LEDs.
    assert_eq!(h.writes[1][2 + 16 * 3], 0);
    assert_eq!(h.writes[4][2 + 24 * 3 - 1], 153);
}

#[test]
fn sl_v2_and_infinity_packets() {
    use crate::unihub::{channel_packets, Hub};
    let c = [freergb_core::Rgb {
        r: 200,
        g: 100,
        b: 250,
    }; 16];
    let v2 = channel_packets(Hub::SlV2, 2, &c);
    assert_eq!(&v2[0][..4], &[0xe0, 0x10, 0x60, 0x21]);
    // limited to a sum of 460, wire order red, blue, green
    assert_eq!(&v2[1][..5], &[0xe0, 0x32, 167, 209, 83]);
    assert_eq!(v2[2].len(), 353);
    let infinity = channel_packets(Hub::SlInfinity, 5, &c);
    assert_eq!(&infinity[0][..5], &[0xe0, 0x10, 0x60, 3, 4]);
    assert_eq!(&infinity[2][..3], &[0xe0, 0x15, 1]);
}

#[test]
fn hubs_refuse_partial_fans_and_the_sl_stays_off() {
    let mut h = Fake::default();
    let zones = [freergb_module_api::Zone {
        name: "Channel 1".into(),
        leds: 21,
    }];
    assert!(crate::LianLi::default()
        .initialize_with_zones(&hub_info(0xa101), Some(&zones), &mut h)
        .is_err());
    assert!(!crate::table::identify(&hub_info(0xa100)).supported);
    assert!(h.writes.is_empty());
}

#[test]
fn strimer_sends_twelve_strips_and_one_apply() {
    let mut m = crate::LianLi::default();
    let mut h = Fake::default();
    let caps = m.initialize(&hub_info(0xa200), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 282);
    let c = freergb_core::Rgb { r: 1, g: 2, b: 3 };
    m.frame(&[c; 282], &mut h).unwrap();
    assert_eq!(h.writes.len(), 25);
    assert!(h.writes.iter().all(|w| w.len() == 255 && w[0] == 0xe0));
    assert_eq!(&h.writes[0][1..5], &[0x30, 1, 3, 2]);
    assert_eq!(&h.writes[1][1..7], &[0x10, 1, 0, 1, 0, 0]);
    assert_eq!(&h.writes[24][1..4], &[0x2c, 0x0f, 0xff]);
    // A second frame right away is dropped, upstream waits 90 ms.
    m.frame(&[c; 282], &mut h).unwrap();
    assert_eq!(h.writes.len(), 25);
}
