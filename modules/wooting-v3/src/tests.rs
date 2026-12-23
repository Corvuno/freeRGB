// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX_3PAD, MATRIX_60, MATRIX_80HE, MATRIX_FULL, MATRIX_TKL};
use crate::report;
use crate::table::{identify, model};
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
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

fn iface(pid: u16, usage_page: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x31E3,
        pid,
        interface: 0,
        usage_page,
        usage: 0,
        product: None,
    }
}

fn count<const W: usize, const H: usize>(m: &[[Option<u8>; W]; H]) -> usize {
    m.iter().flatten().filter(|v| v.is_some()).count()
}

#[test]
fn every_base_pid_and_its_two_siblings_are_detected_on_usage_page_v3() {
    for base in [
        0x1100u16, 0x1200, 0x1210, 0x1220, 0x1230, 0x1300, 0x1310, 0x1320, 0x1340, 0x1400, 0x1510,
    ] {
        for pid in [base, base | 1, base | 2] {
            assert!(identify(&iface(pid, 0xFF55)).supported, "{pid:04X}");
        }
        assert!(!identify(&iface(base | 3, 0xFF55)).supported);
        assert!(
            !identify(&iface(base, 0x1337)).supported,
            "V2 page must not match"
        );
    }
    assert_eq!(model(0x1201), Some("Wooting Two"));
}

#[test]
fn matrix_tables_have_upstream_key_counts() {
    assert_eq!(count(&MATRIX_FULL), 110);
    assert_eq!(count(&MATRIX_TKL), 89);
    assert_eq!(count(&MATRIX_80HE), 94);
    assert_eq!(count(&MATRIX_60), 67);
    assert_eq!(count(&MATRIX_3PAD), 17);
    // spot checks from upstream: row 0 of the full layout starts at framebuffer index 0
    assert_eq!(MATRIX_FULL[0][0], Some(0));
}

#[test]
fn layout_follows_pid_family_like_upstream() {
    assert_eq!(report::cells(0x1100).unwrap().0.len(), 89);
    assert_eq!(report::cells(0x1401).unwrap().0.len(), 94);
    assert_eq!(report::cells(0x1341).unwrap().0.len(), 67);
    assert_eq!(report::cells(0x1510).unwrap().0.len(), 17);
    assert_eq!(report::cells(0x1231).unwrap().0.len(), 110);
    assert!(report::cells(0x1600).is_none());
}

#[test]
fn rgb565_matches_upstream_macro() {
    // RGB32ToRGBcolor16 on 0x00BBGGRR: R5 at bits 11..15, G6 at 5..10, B5 at 0..4.
    assert_eq!(report::rgb565(Rgb { r: 255, g: 0, b: 0 }), 0xF800);
    assert_eq!(report::rgb565(Rgb { r: 0, g: 255, b: 0 }), 0x07E0);
    assert_eq!(report::rgb565(Rgb { r: 0, g: 0, b: 255 }), 0x001F);
    assert_eq!(
        report::rgb565(Rgb {
            r: 0x12,
            g: 0x34,
            b: 0x56
        }),
        ((0x12 >> 3) << 11) | ((0x34 >> 2) << 5) | (0x56 >> 3)
    );
}

#[test]
fn frame_puts_each_key_at_its_framebuffer_slot_little_endian() {
    let slots = [0usize, 125];
    let colors = [Rgb { r: 255, g: 0, b: 0 }, Rgb { r: 0, g: 0, b: 255 }];
    let buf = report::frame(&colors, &slots);
    assert_eq!(buf.len(), 2046);
    assert_eq!(&buf[0..4], &[0x04, 0xD1, 0xDA, 0x0B]);
    // slot 0 at bytes 4..6, little-endian 0xF800
    assert_eq!(&buf[4..6], &[0x00, 0xF8]);
    // slot 125 at bytes 4 + 250 = 254..256, blue 0x001F
    assert_eq!(&buf[254..256], &[0x1F, 0x00]);
    // an unused slot stays black
    assert_eq!(&buf[6..8], &[0, 0]);
}

#[test]
fn module_initialize_sends_the_init_feature_then_one_write_per_frame() {
    let mut m = crate::WootingV3::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&iface(0x1200, 0xFF55), &mut rec).unwrap();
    assert_eq!(caps.layout.leds.len(), 110);
    assert_eq!(
        rec.features,
        vec![vec![0x00, 0xD0, 0xDA, 33, 0, 0, 0, 0]],
        "one init feature report, as upstream SendInitialize"
    );
    assert!(rec.writes.is_empty());
    m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; 110], &mut rec)
        .unwrap();
    assert_eq!(rec.writes.len(), 1);
    assert_eq!(rec.writes[0].len(), 2046);
    assert!(m
        .frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 109], &mut rec)
        .is_err());
}
