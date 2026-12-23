// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report;
use crate::table::identify;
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
        panic!("no reads")
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream uses hid_write")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
}

fn iface(interface: i32) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x03F0,
        pid: 0x0CC2,
        interface,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn detector_matches_upstream_row() {
    assert!(identify(&iface(3)).supported);
    assert!(!identify(&iface(0)).supported);
}

#[test]
fn packets_are_sequenced_and_hold_twenty_colours() {
    let colors: Vec<Rgb> = (0..74).map(|n| Rgb { r: n, g: 1, b: 2 }).collect();
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 4);
    for (seq, p) in packets.iter().enumerate() {
        assert_eq!(&p[0..4], &[0x44, 0x02, seq as u8, 0x00]);
    }
    // colour i starts at byte 4 + 3i: colour 19 is bytes 61..=63; colour 20 starts packet 1
    assert_eq!(&packets[0][61..64], &[19, 1, 2]);
    assert_eq!(&packets[1][4..7], &[20, 1, 2]);
    // 74 = 20 + 20 + 20 + 14: packet 3 holds 14 colours, the rest is zero
    assert_eq!(&packets[3][4 + 13 * 3..4 + 13 * 3 + 3], &[73, 1, 2]);
    assert!(packets[3][4 + 14 * 3..].iter().all(|&b| b == 0));
}

#[test]
fn init_and_frame_writes_through_the_module() {
    let mut m = crate::HyperXOrigins265::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&iface(3), &mut rec).unwrap();
    assert_eq!(caps.layout.leds.len(), 74);
    m.frame(&vec![Rgb { r: 9, g: 9, b: 9 }; 74], &mut rec)
        .unwrap();
    assert_eq!(rec.writes.len(), 5);
    assert_eq!(&rec.writes[0][0..4], &[0x44, 0x01, 0x04, 0x00]);
    assert!(m
        .frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 73], &mut rec)
        .is_err());
}

#[test]
fn layout_places_every_key_inside_the_matrix_width() {
    let cells = report::cells();
    assert_eq!(cells.len(), 74);
    assert!(cells.iter().filter(|c| c.2 < 5).all(|c| c.1 < 15));
    let mut pos: Vec<(u16, u16)> = cells.iter().map(|c| (c.1, c.2)).collect();
    pos.sort();
    assert!(
        pos.windows(2).all(|w| w[0] != w[1]),
        "two LEDs share a position"
    );
}
