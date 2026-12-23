// SPDX-License-Identifier: GPL-2.0-or-later
use crate::layouts::BOARDS;
use crate::report::{self, PACKET, SLOTS};
use crate::table::identify;
use crate::CoolerMasterKeyboardV1;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    /// reply for the firmware request (index 4 holds the layout digit)
    firmware: Option<Vec<u8>>,
    last_write_was_firmware: bool,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.last_write_was_firmware = b[1] == 0x01;
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, n: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        if self.last_write_was_firmware {
            if let Some(f) = self.firmware.clone() {
                return Ok(f);
            }
        }
        Ok(vec![0; n])
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream V1 keyboard uses hid_write and hid_read only")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn detected(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x2516,
        pid,
        interface: 1,
        usage_page: 0xFF00,
        usage: 1,
        product: None,
    }
}

fn firmware_reply(digit: u8) -> Vec<u8> {
    let mut r = vec![0u8; PACKET];
    r[4] = digit;
    r
}

#[test]
fn identify_takes_the_three_v1_pids_on_interface_1() {
    for pid in [0x003C, 0x003B, 0x0047] {
        assert!(identify(&detected(pid)).supported, "{pid:04X}");
    }
    assert!(
        !identify(&detected(0x0065)).supported,
        "MM530 is not a keyboard"
    );
    let mut wrong = detected(0x003C);
    wrong.interface = 0;
    assert!(!identify(&wrong).supported);
}

#[test]
fn firmware_digit_selects_the_layout_and_defaults_to_ansi() {
    assert_eq!(report::layout_from_firmware(&firmware_reply(b'1')), 1);
    assert_eq!(report::layout_from_firmware(&firmware_reply(b'2')), 2);
    assert_eq!(report::layout_from_firmware(&firmware_reply(b'3')), 3);
    assert_eq!(report::layout_from_firmware(&firmware_reply(b'0')), 1);
    assert_eq!(report::layout_from_firmware(&[]), 1);
}

#[test]
fn control_mode_and_firmware_request_are_the_upstream_bytes() {
    assert_eq!(&report::control_mode(0x02)[0..3], &[0x00, 0x41, 0x02]);
    assert_eq!(&report::firmware_request()[0..3], &[0x00, 0x01, 0x02]);
}

#[test]
fn frame_packets_follow_the_upstream_layout() {
    let mut by_value = [Rgb { r: 0, g: 0, b: 0 }; SLOTS];
    by_value[119] = Rgb { r: 1, g: 2, b: 3 };
    let packets = report::frame(&by_value);
    assert_eq!(packets.len(), 8);
    for (p, pkt) in packets.iter().enumerate() {
        assert_eq!(pkt.len(), PACKET);
        assert_eq!(&pkt[0..4], &[0x00, 0xC0, 0x02, (p * 2) as u8]);
        assert_eq!(pkt[4], 0x00);
    }
    // value 119 is packet 7, key 7 within it: 5 + 7 * 3
    assert_eq!(&packets[7][26..29], &[1, 2, 3]);
}

#[test]
fn initialize_reads_the_layout_and_builds_the_matching_board() {
    let mut m = CoolerMasterKeyboardV1::default();
    let mut rec = Rec {
        firmware: Some(firmware_reply(b'2')),
        ..Default::default()
    };
    let caps = m.initialize(&detected(0x003B), &mut rec).unwrap();
    // Pro L ISO: 109 keys, 21 x 6 grid
    assert_eq!(caps.layout.leds.len(), 109);
    assert_eq!((caps.layout.width, caps.layout.height), (21, 6));
    assert_eq!(
        &rec.writes[0][0..3],
        &[0x00, 0x41, 0x00],
        "firmware mode first, as upstream"
    );
    assert!(BOARDS.iter().any(|b| b.pid == 59 && b.layout == 2));
}

#[test]
fn frame_switches_to_manual_then_writes_eight_packets() {
    let mut m = CoolerMasterKeyboardV1::default();
    let mut rec = Rec {
        firmware: Some(firmware_reply(b'1')),
        ..Default::default()
    };
    let caps = m.initialize(&detected(0x003C), &mut rec).unwrap();
    let n = caps.layout.leds.len();
    assert_eq!(n, 87);
    let before = rec.writes.len();
    m.frame(&vec![Rgb { r: 9, g: 9, b: 9 }; n], &mut rec)
        .unwrap();
    let frame_writes = &rec.writes[before..];
    assert_eq!(frame_writes.len(), 9);
    assert_eq!(&frame_writes[0][0..3], &[0x00, 0x41, 0x02]);
    assert!(frame_writes[1..].iter().all(|w| w[1] == 0xC0));
}

#[test]
fn no_save_command_is_ever_sent() {
    let mut m = CoolerMasterKeyboardV1::default();
    let mut rec = Rec {
        firmware: Some(firmware_reply(b'1')),
        ..Default::default()
    };
    let caps = m.initialize(&detected(0x0047), &mut rec).unwrap();
    m.frame(
        &vec![Rgb { r: 1, g: 1, b: 1 }; caps.layout.leds.len()],
        &mut rec,
    )
    .unwrap();
    // SaveProfile is 52 28, SaveActiveProfile and the profile select are 51 ...
    assert!(rec.writes.iter().all(|w| w[1] != 0x52 && w[1] != 0x51));
}

#[test]
fn frame_refuses_a_wrong_colour_count() {
    let mut m = CoolerMasterKeyboardV1::default();
    let mut rec = Rec {
        firmware: Some(firmware_reply(b'1')),
        ..Default::default()
    };
    m.initialize(&detected(0x003C), &mut rec).unwrap();
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }], &mut rec).is_err());
}
