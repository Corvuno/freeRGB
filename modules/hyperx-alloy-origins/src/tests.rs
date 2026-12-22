// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report;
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

fn iface(vid: u16, pid: u16, interface: i32, usage_page: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface,
        usage_page,
        usage: 0,
        product: None,
    }
}

#[test]
fn skip_positions_are_ascending_and_expand_to_126() {
    assert!(report::SKIP_IDX.windows(2).all(|w| w[0] < w[1]));
    let colors = vec![Rgb { r: 9, g: 9, b: 9 }; report::LED_COUNT];
    assert_eq!(report::expand(&colors).len(), 126);
    let out = report::expand(&colors);
    assert_eq!(out[23], Rgb { r: 0, g: 0, b: 0 });
    assert_eq!(out[22], Rgb { r: 9, g: 9, b: 9 });
    assert_eq!(out[24], Rgb { r: 9, g: 9, b: 9 });
}

#[test]
fn init_packet_and_empty_packet_bytes() {
    let i = report::init();
    assert_eq!(&i[0..10], &[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 0, 0x09]);
    let empty = report::color_packet(&[]);
    assert_eq!(&empty[0..5], &[0, 0x81, 0, 0, 0]);
    assert!(empty[5..].iter().all(|&b| b == 0));
}

#[test]
fn frame_positions_follow_upstream_packets() {
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; report::LED_COUNT];
    colors[22] = Rgb { r: 1, g: 2, b: 3 };
    colors[23] = Rgb { r: 7, g: 7, b: 7 }; // position 23 is skipped, so this LED lands at 24
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 9);
    // output index 22: packet 1, slot 6 -> bytes 25..=28
    assert_eq!(&packets[1][25..29], &[0x81, 1, 2, 3]);
    // skipped output 23: packet 1, slot 7 stays black
    assert_eq!(&packets[1][29..33], &[0x81, 0, 0, 0]);
    // colour 23 at output 24: packet 1, slot 8 -> bytes 33..=36
    assert_eq!(&packets[1][33..37], &[0x81, 7, 7, 7]);
    // 126 entries: packets 0..=6 full (112), packet 7 has 14, packet 8 is the empty packet
    assert_eq!(packets[7][1 + 13 * 4], 0x81);
    assert_eq!(&packets[8][0..5], &[0, 0x81, 0, 0, 0]);
}

#[test]
fn frame_sends_init_then_nine_packets() {
    let mut m = crate::HyperXAlloyOrigins::default();
    let mut h = Rec::default();
    let i = iface(0x0951, 0x16E5, 3, 0xFF01);
    let caps = m.initialize(&i, &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 107);
    assert!(h.features.is_empty());
    m.frame(&vec![Rgb { r: 1, g: 1, b: 1 }; 107], &mut h)
        .unwrap();
    assert_eq!(h.features.len(), 10);
    assert_eq!(h.features[0], report::init().to_vec());
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }], &mut h).is_err());
}

#[test]
fn hp_usage_page_and_interface_zero_rows() {
    use crate::table::identify;
    assert!(identify(&iface(0x03F0, 0x0591, 3, 0xFF90)).supported);
    assert!(!identify(&iface(0x03F0, 0x0591, 3, 0x0001)).supported);
    assert!(identify(&iface(0x0951, 0x16E5, 0, 0x0001)).supported);
    assert!(!identify(&iface(0x0951, 0x16E5, 1, 0)).supported);
}
