// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;
use freergb_module_api::sdk::Hid;
use freergb_module_api::ErrorCode;

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    reads: std::collections::VecDeque<Vec<u8>>,
    feature_requests: Vec<Vec<u8>>,
}

impl Hid for Rec {
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(r.to_vec());
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads
            .pop_front()
            .ok_or_else(|| ModuleError::new(ErrorCode::Protocol, "no report"))
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("DS4 colour uses output reports")
    }
    fn get_feature(&mut self, p: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        self.feature_requests.push(p.to_vec());
        Ok(vec![0; 64])
    }
}

fn ds4(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x054c,
        pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn crc32_matches_the_standard_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn dualshock4_pids_are_supported() {
    for pid in [0x05c4, 0x09cc, 0x0ba0] {
        assert!(table::identify(&ds4(pid)).supported, "{pid:x}");
    }
    assert!(!table::identify(&ds4(0x9999)).supported);
}

#[test]
fn usb_frame_is_the_eleven_byte_report() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    m.initialize(&ds4(0x05c4), &mut h).unwrap();
    assert_eq!(h.feature_requests, vec![vec![0x02]]);
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }], &mut h).unwrap();
    assert_eq!(h.writes, vec![vec![0x05, 0x07, 0, 0, 0, 0, 1, 2, 3, 0, 0]]);
}

#[test]
fn bluetooth_is_detected_from_report_0x11_and_frame_is_78_bytes_with_crc() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    h.reads.push_back(vec![0x01, 0, 0]);
    h.reads.push_back(vec![0x11; 64]);
    m.initialize(&ds4(0x05c4), &mut h).unwrap();
    m.frame(
        &[Rgb {
            r: 10,
            g: 20,
            b: 30,
        }],
        &mut h,
    )
    .unwrap();
    let w = &h.writes[0];
    assert_eq!(w.len(), 78);
    assert_eq!(&w[..8], &[0x11, 0xC0, 0x00, 0x07, 0, 0, 0, 0]);
    assert_eq!(&w[8..11], &[10, 20, 30]);
    // CRC over the 75 bytes that start with the 0xA2 the transport adds.
    let mut signed = vec![0xa2u8];
    signed.extend_from_slice(&w[..74]);
    assert_eq!(signed.len(), 75);
    assert_eq!(&w[74..78], &crc32(&signed).to_le_bytes());
}

#[test]
fn only_one_colour_is_accepted() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    m.initialize(&ds4(0x05c4), &mut h).unwrap();
    assert!(m.frame(&[], &mut h).is_err());
    assert!(h.writes.is_empty());
}

fn dualsense(pid: u16, interface: i32) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x054c,
        pid,
        interface,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

fn six(c0: Rgb, players: [u8; 5]) -> Vec<Rgb> {
    let mut v = vec![c0];
    v.extend(players.iter().map(|&x| Rgb { r: x, g: 0, b: 0 }));
    v
}

#[test]
fn dualsense_pids_are_supported() {
    assert!(table::identify(&dualsense(0x0ce6, 0)).supported);
    assert!(table::identify(&dualsense(0x0df2, 0)).supported);
}

#[test]
fn dualsense_usb_report_matches_upstream_layout() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    let caps = m.initialize(&dualsense(0x0ce6, 3), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 6);
    assert!(h.feature_requests.is_empty() && h.reads.is_empty());
    let colours = six(Rgb { r: 1, g: 2, b: 3 }, [0, 9, 0, 0, 7]);
    m.frame(&colours, &mut h).unwrap();
    let w = &h.writes[0];
    assert_eq!(w.len(), 48);
    assert_eq!(&w[..3], &[0x02, 0x0F, 0x55]);
    assert_eq!(w[9], 0x01); // direct mode
    assert_eq!(w[39], 0xFF);
    assert_eq!(w[43], 0x01); // 0x02 - default brightness
                             // player bits: LED 2 and LED 5 lit, LED 1, 3, 4 dark
    assert_eq!(w[44], 0x20 | 0b10010);
    assert_eq!(&w[45..48], &[1, 2, 3]);
}

#[test]
fn dualsense_bluetooth_is_interface_minus_one_and_has_crc() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    m.initialize(&dualsense(0x0ce6, -1), &mut h).unwrap();
    m.frame(&six(Rgb { r: 4, g: 5, b: 6 }, [0; 5]), &mut h)
        .unwrap();
    let w = &h.writes[0];
    assert_eq!(w.len(), 78);
    assert_eq!(&w[..4], &[0x31, 0x02, 0x0F, 0x55]);
    assert_eq!(w[10], 0x01);
    assert_eq!(w[40], 0xFF);
    assert_eq!(w[43], 0x02);
    assert_eq!(w[44], 0x01); // 0x02 - default brightness
    assert_eq!(w[45], 0x20); // no player LED lit
    assert_eq!(&w[46..49], &[4, 5, 6]);
    let mut signed = vec![0xa2u8];
    signed.extend_from_slice(&w[..74]);
    assert_eq!(&w[74..78], &crc32(&signed).to_le_bytes());
}

#[test]
fn dualsense_frame_needs_six_colours() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    m.initialize(&dualsense(0x0ce6, 0), &mut h).unwrap();
    assert!(m.frame(&[Rgb { r: 1, g: 1, b: 1 }], &mut h).is_err());
    assert!(h.writes.is_empty());
}

#[test]
fn unknown_pid_fails_without_io() {
    let mut m = SonyGamepad::default();
    let mut h = Rec::default();
    let e = m.initialize(&dualsense(0x9999, 0), &mut h).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(h.writes.is_empty() && h.feature_requests.is_empty());
}
