// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX_60, MATRIX_65};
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

fn iface(pid: u16, interface: i32, vid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

fn keys_of<const W: usize>(m: &[[Option<u8>; W]; 5]) -> Vec<u8> {
    m.iter().flatten().filter_map(|v| *v).collect()
}

#[test]
fn detector_rows_match_upstream_per_os() {
    // Upstream: interface 3 under _WIN32, interface 0 everywhere else.
    let n = if cfg!(windows) { 3 } else { 0 };
    let other = if cfg!(windows) { 0 } else { 3 };
    assert!(identify(&iface(0x1734, n, 0x0951)).supported);
    assert!(identify(&iface(0x0C8E, n, 0x03F0)).supported);
    assert!(identify(&iface(0x038F, n, 0x03F0)).supported);
    assert!(!identify(&iface(0x038F, other, 0x03F0)).supported);
    assert!(!identify(&iface(0x1734, 1, 0x0951)).supported);
    assert!(!identify(&iface(0x038F, n, 0x0951)).supported);
    assert_eq!(
        identify(&iface(0x038F, n, 0x03F0)).model.as_deref(),
        Some("HyperX Alloy Origins 65 (HP)")
    );
}

#[test]
fn key_tables_have_upstream_cells() {
    // Spot checks taken from the upstream matrix_map_60 / matrix_map_65 rows.
    assert_eq!(MATRIX_60[0][0], Some(1));
    assert_eq!(MATRIX_60[2][12], None);
    assert_eq!(MATRIX_60[4][13], Some(70));
    assert_eq!(MATRIX_65[3][13], Some(73));
    assert_eq!(MATRIX_65[3][14], Some(72));
    assert_eq!(MATRIX_65[4][14], Some(76));
    assert_eq!(MATRIX_65[4][13], Some(75));
    assert_eq!(MATRIX_65[4][12], Some(74));
    assert_eq!(MATRIX_65[4][11], Some(68));
}

#[test]
fn key_tables_list_each_led_once() {
    let mut k60 = keys_of(&MATRIX_60);
    k60.sort();
    assert_eq!(k60.len(), 63);
    assert!(k60.windows(2).all(|w| w[0] != w[1]));
    assert_eq!(*k60.last().unwrap(), 70);
    let mut k65 = keys_of(&MATRIX_65);
    k65.sort();
    assert_eq!(k65.len(), 69);
    assert!(k65.windows(2).all(|w| w[0] != w[1]));
    assert_eq!(*k65.last().unwrap(), 76);
}

#[test]
fn unplaced_keys_stay_inside_the_matrix_width() {
    for (pid, width, count) in [(0x1734u16, 14u16, 71usize), (0x038F, 15, 77)] {
        let layout = report::layout(pid).unwrap();
        assert_eq!(layout.cells.len(), count);
        assert!(layout.cells.iter().all(|c| c.1 < width));
        let mut pos: Vec<(u16, u16)> = layout.cells.iter().map(|c| (c.1, c.2)).collect();
        pos.sort();
        assert!(
            pos.windows(2).all(|w| w[0] != w[1]),
            "two LEDs share a position"
        );
    }
}

#[test]
fn layouts_have_upstream_led_counts() {
    assert_eq!(report::layout(0x1734).unwrap().led_count, 71);
    assert_eq!(report::layout(0x0C8E).unwrap().led_count, 71);
    assert_eq!(report::layout(0x038F).unwrap().led_count, 77);
    assert!(report::layout(0x0000).is_none());
}

#[test]
fn init_report_uses_byte_nine_five() {
    let i = report::init();
    assert_eq!(&i[0..10], &[0, 0x04, 0xF2, 0, 0, 0, 0, 0, 0, 0x05]);
}

#[test]
fn packets_hold_sixteen_colours_each() {
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; 71];
    colors[15] = Rgb { r: 1, g: 2, b: 3 };
    colors[16] = Rgb { r: 4, g: 5, b: 6 };
    colors[70] = Rgb { r: 7, g: 8, b: 9 };
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 5);
    // colour 15 is the last slot of packet 0: marker at 61, RGB at 62..=64
    assert_eq!(&packets[0][61..65], &[0x81, 1, 2, 3]);
    // colour 16 is slot 0 of packet 1
    assert_eq!(&packets[1][1..5], &[0x81, 4, 5, 6]);
    // colour 70 is slot 6 of packet 4 (16*4 + 6 = 70): 7 colours in the last packet
    assert_eq!(&packets[4][25..29], &[0x81, 7, 8, 9]);
    assert!(packets[4][29..].iter().all(|&b| b == 0));
}

#[test]
fn frame_of_77_keys_ends_with_thirteen_colours() {
    let colors = vec![Rgb { r: 9, g: 9, b: 9 }; 77];
    let packets = report::frame(&colors);
    assert_eq!(packets.len(), 5);
    assert_eq!(packets[4][1], 0x81);
    assert_eq!(packets[4][4 * 12 + 1], 0x81);
    assert_eq!(packets[4][4 * 13 + 1], 0);
}

#[test]
fn frame_sends_init_then_five_packets() {
    let mut m = crate::HyperXAlloyOrigins60and65::default();
    let i = iface(0x1734, if cfg!(windows) { 3 } else { 0 }, 0x0951);
    let mut rec = Rec::default();
    m.initialize(&i, &mut rec).unwrap();
    m.frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 71], &mut rec)
        .unwrap();
    assert_eq!(rec.features.len(), 6);
    assert_eq!(rec.features[0][9], 0x05);
    assert!(rec.features[1..]
        .iter()
        .all(|f| f.len() == 65 && f[1] == 0x81 || f[0] == 0));
    assert!(m
        .frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 70], &mut rec)
        .is_err());
}
