// SPDX-License-Identifier: GPL-2.0-or-later
use crate::matrix_table::{MATRIX_FULL, MATRIX_TKL};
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

fn iface(vid: u16, pid: u16, usage_page: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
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
fn crc16_matches_the_standard_check_value() {
    // CRC-16/XMODEM check value for "123456789" is 0x31C3, the algorithm upstream implements.
    assert_eq!(report::crc16_ccitt(b"123456789"), 0x31C3);
}

#[test]
fn identify_accepts_only_legacy_vid_and_usage_page_1337() {
    assert!(identify(&iface(0x03EB, 0xFF01, 0x1337)).supported);
    assert!(identify(&iface(0x03EB, 0xFF02, 0x1337)).supported);
    assert!(!identify(&iface(0x03EB, 0xFF03, 0x1337)).supported);
    assert!(
        !identify(&iface(0x31E3, 0xFF01, 0x1337)).supported,
        "new VID is V2"
    );
    assert!(
        !identify(&iface(0x03EB, 0xFF01, 0xFF55)).supported,
        "V3 page is not V1"
    );
    assert_eq!(model(0xFF02), Some("Wooting Two (Legacy)"));
}

#[test]
fn layouts_follow_the_pid_as_upstream() {
    assert_eq!(report::cells(0xFF01).unwrap().0.len(), count(&MATRIX_TKL));
    assert_eq!(report::cells(0xFF02).unwrap().0.len(), count(&MATRIX_FULL));
    assert!(report::cells(0x1200).is_none());
}

#[test]
fn init_is_the_upstream_feature_report() {
    assert_eq!(report::init_feature(), [0x00, 0xD0, 0xDA, 33, 0, 0, 0, 0]);
}

#[test]
fn frame_is_five_crc_checked_reports_in_upstream_order() {
    let reports = report::frame(&[], &[]);
    assert_eq!(reports.len(), 5);
    for (p, r) in reports.iter().enumerate() {
        assert_eq!(r.len(), 129);
        assert_eq!(&r[0..4], &[0, 0xD0, 0xDA, 11]);
        assert_eq!((r[4], r[5]), report::PARTS[p]);
        let crc = report::crc16_ccitt(&r[..127]);
        assert_eq!(r[127], (crc & 0xFF) as u8);
        assert_eq!(r[128], (crc >> 8) as u8);
    }
    // an all-black frame leaves every colour byte zero
    assert!(reports.iter().all(|r| r[6..102].iter().all(|b| *b == 0)));
}

#[test]
fn led_zero_lands_in_part_zero_with_planar_rgb() {
    // framebuffer slot 0 is LED 0 (row 0, col 0): buffer 0, pwm index 0.
    let reports = report::frame(
        &[Rgb {
            r: 10,
            g: 20,
            b: 30,
        }],
        &[0],
    );
    assert_eq!(reports[0][6], 10);
    assert_eq!(reports[0][6 + 0x10], 20);
    assert_eq!(reports[0][6 + 0x20], 30);
}

#[test]
fn led_116_lands_in_part_four_with_pwm_index_0x3a() {
    // LED 116 is row 0, col 20 = framebuffer slot 20. 116 >= 96 -> part 4, 116 % 24 = 20 -> pwm 0x3A.
    let reports = report::frame(&[Rgb { r: 1, g: 2, b: 3 }], &[20]);
    assert_eq!(reports[4][6 + 0x3A], 1);
    assert_eq!(reports[4][6 + 0x3A + 0x10], 2);
    assert_eq!(reports[4][6 + 0x3A + 0x20], 3);
}

#[test]
fn module_initialize_sends_init_then_five_reports_per_frame() {
    let mut m = crate::WootingV1::default();
    let mut rec = Rec::default();
    let caps = m
        .initialize(&iface(0x03EB, 0xFF02, 0x1337), &mut rec)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), count(&MATRIX_FULL));
    assert_eq!(rec.features, vec![vec![0x00, 0xD0, 0xDA, 33, 0, 0, 0, 0]]);
    let n = caps.layout.leds.len();
    m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; n], &mut rec)
        .unwrap();
    assert_eq!(rec.writes.len(), 5);
    assert!(rec.writes.iter().all(|w| w.len() == 129));
    assert!(m
        .frame(&vec![Rgb { r: 0, g: 0, b: 0 }; n - 1], &mut rec)
        .is_err());
}
