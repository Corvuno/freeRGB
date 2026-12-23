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
        pid: 0x08C2,
        interface,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn detector_matches_upstream_row() {
    assert!(identify(&iface(2)).supported);
    assert!(!identify(&iface(0)).supported);
}

#[test]
fn init_and_colour_packet_bytes() {
    let i = report::init();
    assert_eq!(&i[0..4], &[0x44, 0x01, 0x04, 0x00]);
    assert!(i[4..].iter().all(|&b| b == 0));
    let colors: Vec<Rgb> = (0..10)
        .map(|n| Rgb {
            r: n,
            g: n + 1,
            b: n + 2,
        })
        .collect();
    let p = report::color_packet(&colors);
    assert_eq!(&p[0..4], &[0x44, 0x02, 0x00, 0x00]);
    assert_eq!(&p[4..7], &[0, 1, 2]);
    assert_eq!(&p[4 + 9 * 3..4 + 9 * 3 + 3], &[9, 10, 11]);
    assert!(p[34..].iter().all(|&b| b == 0));
}

#[test]
fn frame_writes_init_then_colours() {
    let mut m = crate::HyperXEve1800::default();
    let mut rec = Rec::default();
    m.initialize(&iface(2), &mut rec).unwrap();
    m.frame(&[Rgb { r: 5, g: 6, b: 7 }; 10], &mut rec).unwrap();
    assert_eq!(rec.writes.len(), 2);
    assert_eq!(rec.writes[0][0..3], [0x44, 0x01, 0x04]);
    assert_eq!(rec.writes[1][0..2], [0x44, 0x02]);
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 9], &mut rec).is_err());
}
