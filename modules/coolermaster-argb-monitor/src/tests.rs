// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report::{self, PACKET};
use crate::table::{identify, PIDS};
use crate::CoolerMasterArgbMonitor;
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
        panic!("upstream monitor direct colour uses hid_write only")
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn detected(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x2516,
        pid,
        interface: 0,
        usage_page: 0xFF00,
        usage: 1,
        product: None,
    }
}

#[test]
fn identify_takes_both_monitors_on_interface_0() {
    for pid in PIDS {
        assert!(identify(&detected(pid)).supported, "{pid:04X}");
    }
    let mut wrong = detected(0x01BB);
    wrong.interface = 1;
    assert!(!identify(&wrong).supported);
    assert!(
        !identify(&detected(0x01A9)).supported,
        "desk is a separate module"
    );
}

#[test]
fn control_packet_is_the_upstream_software_mode_bytes() {
    assert_eq!(
        &report::control(true)[1..7],
        &[0x80, 0x07, 0x02, 0x02, 0x00, 0x01]
    );
    assert_eq!(report::control(false)[6], 0x00);
}

#[test]
fn direct_frame_has_seven_packets_with_the_upstream_headers() {
    let packets = report::frame(&[Rgb { r: 9, g: 8, b: 7 }; 47]);
    assert_eq!(packets.len(), 7);
    assert_eq!(&packets[0][1..7], &[0x00, 0x07, 0x02, 0x02, 0x01, 0x80]);
    assert_eq!(packets[1][1], 1);
    assert_eq!(packets[6][1], 0x86);
    for p in &packets {
        assert_eq!(p.len(), PACKET);
        assert_eq!(p[0], 0);
    }
}

#[test]
fn led_colours_land_at_the_upstream_offsets() {
    let mut colours = vec![Rgb { r: 0, g: 0, b: 0 }; 47];
    colours[0] = Rgb { r: 1, g: 2, b: 3 };
    colours[19] = Rgb { r: 4, g: 5, b: 6 }; // buffer offset 57: last byte of packet 0 before 58
    colours[20] = Rgb { r: 7, g: 8, b: 9 }; // buffer offset 60: packet 1, data offset 2
    let packets = report::frame(&colours);
    assert_eq!(&packets[0][7..10], &[1, 2, 3]);
    assert_eq!(&packets[0][64..65], &[4]);
    assert_eq!(&packets[1][4..7], &[7, 8, 9]);
}

#[test]
fn initialize_sends_nothing_and_the_first_frame_enables_software_control() {
    let mut m = CoolerMasterArgbMonitor::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&detected(0x01BF), &mut rec).unwrap();
    assert!(rec.writes.is_empty(), "constructor sends nothing upstream");
    assert_eq!(caps.layout.leds.len(), 47);
    m.frame(&[Rgb { r: 1, g: 1, b: 1 }; 47], &mut rec).unwrap();
    assert_eq!(rec.writes[0], report::control(true).to_vec());
    assert_eq!(rec.writes.len(), 8);
    m.frame(&[Rgb { r: 1, g: 1, b: 1 }; 47], &mut rec).unwrap();
    assert_eq!(
        rec.writes.len(),
        15,
        "no second control packet while already on"
    );
}

#[test]
fn shutdown_before_any_frame_sends_nothing() {
    let mut m = CoolerMasterArgbMonitor::default();
    let mut rec = Rec::default();
    m.initialize(&detected(0x01BB), &mut rec).unwrap();
    m.shutdown(None, &mut rec).unwrap();
    assert!(rec.writes.is_empty());
}

#[test]
fn shutdown_after_a_frame_hands_control_back() {
    let mut m = CoolerMasterArgbMonitor::default();
    let mut rec = Rec::default();
    m.initialize(&detected(0x01BB), &mut rec).unwrap();
    m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 47], &mut rec).unwrap();
    rec.writes.clear();
    m.shutdown(None, &mut rec).unwrap();
    assert_eq!(rec.writes, vec![report::control(false).to_vec()]);
}
