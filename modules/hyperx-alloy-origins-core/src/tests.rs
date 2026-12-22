// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    reply: Vec<u8>,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.reply.clone())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream uses hid_write for colour data")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: if pid == 0x16E6 { 0x0951 } else { 0x03F0 },
        pid,
        interface: 2,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

fn ansi_reply() -> Vec<u8> {
    let mut r = vec![0u8; 65];
    r[56] = 0x09;
    r
}

#[test]
fn key_value_table_matches_upstream_count() {
    // 63 main + 13 fn row + 13 extras keys in KEYBOARD_SIZE_TKL, 89 values upstream.
    assert_eq!(crate::devices_table::KEY_VALUES.len(), 89);
    assert_eq!(crate::devices_table::KEY_VALUES[0], 0);
    assert_eq!(crate::devices_table::KEY_VALUES[8], 48);
    assert_eq!(crate::devices_table::KEY_VALUES[88], 92);
}

#[test]
fn colour_offsets_follow_upstream_formula() {
    // Colour 0 -> value 0: pos 0.  Colour 8 -> value 48: pos 192.
    // Colour 7 -> value 7: pos 9.  Colour 1 -> value 1: pos 1.
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; 89];
    colors[0] = Rgb {
        r: 10,
        g: 20,
        b: 30,
    };
    colors[8] = Rgb {
        r: 40,
        g: 50,
        b: 60,
    };
    colors[7] = Rgb {
        r: 70,
        g: 80,
        b: 90,
    };
    let buf = report::color_buffer(&colors);
    assert_eq!((buf[0], buf[16], buf[32]), (20, 10, 30));
    assert_eq!((buf[192], buf[208], buf[224]), (50, 40, 60));
    assert_eq!((buf[9], buf[25], buf[41]), (80, 70, 90));
}

#[test]
fn chunks_are_sixty_byte_payloads_with_upstream_headers() {
    let buf = [0u8; 380];
    let c = report::chunks(&buf);
    assert_eq!(c.len(), 7);
    assert_eq!(c[0].len(), 65);
    assert_eq!(&c[0][0..5], &[0x00, 0xA2, 0x00, 0x00, 60]);
    assert_eq!(&c[6][0..5], &[0x00, 0xA2, 0x06, 0x00, 20]);
    assert_eq!(c[6].len(), 25);
}

#[test]
fn ansi_initialize_and_frame_write_seven_packets() {
    let mut m = crate::HyperXAlloyOriginsCore::default();
    let mut h = Rec {
        writes: vec![],
        reply: ansi_reply(),
    };
    let caps = m.initialize(&iface(0x16E6), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 89);
    assert_eq!(h.writes[0][1], 0x10);
    h.writes.clear();
    m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; 89], &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 7);
    assert_eq!(h.writes[0][0..5], [0x00, 0xA2, 0x00, 0x00, 60]);
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }], &mut h).is_err());
}

#[test]
fn abnt2_variant_is_refused_without_frame_io() {
    let mut m = crate::HyperXAlloyOriginsCore::default();
    let mut reply = vec![0u8; 65];
    reply[56] = 0x10;
    let mut h = Rec {
        writes: vec![],
        reply,
    };
    assert!(m.initialize(&iface(0x16E6), &mut h).is_err());
}
