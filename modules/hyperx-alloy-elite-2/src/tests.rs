// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::SKIP_INDICES;
use crate::report;
use crate::table::identify;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    features: Vec<Vec<u8>>,
}
impl Hid for Rec {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream uses hid_send_feature_report")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
}

fn iface(vid: u16, pid: u16) -> InterfaceInfo {
    let windows = cfg!(windows);
    InterfaceInfo {
        vid,
        pid,
        interface: if windows { 3 } else { 0 },
        usage_page: if windows { 0xFF90 } else { 0 },
        usage: 0,
        product: None,
    }
}

fn white() -> Rgb {
    Rgb {
        r: 255,
        g: 255,
        b: 255,
    }
}

#[test]
fn detectors_follow_the_target_os() {
    assert!(identify(&iface(0x0951, 0x1711)).supported);
    assert!(identify(&iface(0x03F0, 0x058F)).supported);
    let other = InterfaceInfo {
        interface: if cfg!(windows) { 0 } else { 3 },
        ..iface(0x0951, 0x1711)
    };
    assert!(!identify(&other).supported);
}

#[test]
fn skip_indices_match_upstream() {
    assert_eq!(SKIP_INDICES[0], 23);
    assert_eq!(SKIP_INDICES[15], 113);
    assert_eq!(SKIP_INDICES.len(), 16);
}

#[test]
fn full_frame_is_nine_packets_with_skips_as_black_slots() {
    let colors = vec![white(); 128];
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 9);
    // Stream slot 23 is a skip: packet 1, offset 7 -> marker at byte 29, black at 30..=32.
    assert_eq!(packets[1][29], 0x81);
    assert_eq!(&packets[1][30..33], &[0, 0, 0]);
    // The slot after it holds colour 23: stream slot 24 -> byte 33.
    assert_eq!(&packets[1][33..37], &[0x81, 255, 255, 255]);
    // 128 colours + 16 skips = 144 slots = exactly 9 full packets.
    assert_eq!(packets[8][1], 0x81);
    assert_eq!(packets[8][61], 0x81);
}

#[test]
fn partial_frame_sends_its_last_packet_and_pads_to_nine() {
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; 10];
    colors[9] = Rgb { r: 1, g: 2, b: 3 };
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 9);
    // With 10 colours nothing is skipped: colour 9 is slot 9 of packet 0.
    assert_eq!(&packets[0][37..41], &[0x81, 1, 2, 3]);
    // Slot 10 is past the last colour in packet 0 and stays zero.
    assert!(packets[0][41..].iter().all(|&b| b == 0));
}

#[test]
fn init_and_frame_writes_through_the_module() {
    let mut m = crate::HyperXAlloyElite2::default();
    let i = iface(0x0951, 0x1711);
    let mut rec = Rec::default();
    let caps = m.initialize(&i, &mut rec).unwrap();
    assert_eq!(caps.layout.leds.len(), 128);
    m.frame(&vec![white(); 128], &mut rec).unwrap();
    assert_eq!(rec.features.len(), 10);
    assert_eq!(&rec.features[0][0..3], &[0x00, 0x04, 0xF2]);
    assert!(m.frame(&vec![white(); 127], &mut rec).is_err());
}
