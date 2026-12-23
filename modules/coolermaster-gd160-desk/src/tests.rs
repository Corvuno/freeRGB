// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report::{self, PACKET};
use crate::table::identify;
use crate::CoolerMasterGd160;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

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
        panic!("upstream desk direct colour uses hid_write only")
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn detected() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x2516,
        pid: 0x01A9,
        interface: 0,
        usage_page: 0xFF00,
        usage: 1,
        product: None,
    }
}

#[test]
fn identify_takes_the_gd160_on_interface_0_only() {
    assert!(identify(&detected()).supported);
    let mut wrong = detected();
    wrong.interface = 1;
    assert!(!identify(&wrong).supported);
    let mut monitor = detected();
    monitor.pid = 0x01BB;
    assert!(!identify(&monitor).supported);
}

#[test]
fn control_packets_are_the_upstream_bytes_per_side() {
    let c = report::control(true);
    assert_eq!(&c[0][1..7], &[0x80, 0x07, 0x02, 0x01, 0x00, 0x01]);
    assert_eq!(&c[1][1..7], &[0x80, 0x07, 0x02, 0x02, 0x00, 0x01]);
    assert_eq!(report::control(false)[1][6], 0x00);
}

#[test]
fn frame_has_fourteen_packets_front_then_back() {
    let packets = report::frame(&[Rgb { r: 1, g: 1, b: 1 }; 192]);
    assert_eq!(packets.len(), 14);
    assert_eq!(&packets[0][1..7], &[0x00, 0x07, 0x02, 0x01, 0x01, 0xFF]);
    assert_eq!(&packets[7][1..7], &[0x00, 0x07, 0x02, 0x02, 0x01, 0xFF]);
    assert_eq!(packets[6][1], 0x86);
    assert_eq!(packets[13][1], 0x86);
    for p in &packets {
        assert_eq!(p.len(), PACKET);
    }
}

#[test]
fn back_side_leds_land_in_the_second_side_buffer() {
    let mut colours = vec![Rgb { r: 0, g: 0, b: 0 }; 192];
    colours[0] = Rgb { r: 1, g: 2, b: 3 };
    colours[96] = Rgb { r: 7, g: 8, b: 9 };
    let packets = report::frame(&colours);
    assert_eq!(&packets[0][7..10], &[1, 2, 3]);
    assert_eq!(&packets[7][7..10], &[7, 8, 9]);
}

#[test]
fn initialize_sends_nothing_and_first_frame_enables_software_control() {
    let mut m = CoolerMasterGd160::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&detected(), &mut rec).unwrap();
    assert!(rec.writes.is_empty(), "no ResetDevice writes");
    assert_eq!(caps.layout.leds.len(), 192);
    m.frame(&[Rgb { r: 1, g: 1, b: 1 }; 192], &mut rec).unwrap();
    assert_eq!(rec.writes.len(), 2 + 14);
    m.frame(&[Rgb { r: 1, g: 1, b: 1 }; 192], &mut rec).unwrap();
    assert_eq!(rec.writes.len(), 2 + 14 + 14, "no second control write");
}

#[test]
fn shutdown_after_a_frame_hands_control_back() {
    let mut m = CoolerMasterGd160::default();
    let mut rec = Rec::default();
    m.initialize(&detected(), &mut rec).unwrap();
    m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 192], &mut rec).unwrap();
    rec.writes.clear();
    m.shutdown(None, &mut rec).unwrap();
    assert_eq!(rec.writes, report::control(false).to_vec());
}
