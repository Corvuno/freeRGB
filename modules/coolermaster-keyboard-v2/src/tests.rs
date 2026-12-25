// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report::{self, PACKET};
use crate::table::{identify, PIDS};
use crate::CoolerMasterKeyboardV2;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

const RED: Rgb = Rgb { r: 1, g: 2, b: 3 };
const GREEN: Rgb = Rgb { r: 4, g: 5, b: 6 };

/// Records every write. A read after the firmware request returns `firmware`; other reads return zeros.
#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    firmware: Option<Vec<u8>>,
    last_was_firmware: bool,
}

impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.last_was_firmware = b[1] == 0x12 && b[2] == 0x20;
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, n: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        if self.last_was_firmware {
            if let Some(f) = self.firmware.clone() {
                return Ok(f);
            }
        }
        Ok(vec![0; n])
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream V2 keyboard uses hid_write and hid_read only")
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

/// A firmware reply: the version string as UTF-16LE from byte 8.
fn firmware(text: &str) -> Vec<u8> {
    let mut r = vec![0u8; PACKET];
    for (i, u) in text.encode_utf16().enumerate() {
        r[8 + 2 * i..10 + 2 * i].copy_from_slice(&u.to_le_bytes());
    }
    r
}

/// Every packet the module sends for one frame of this PID, in order.
fn frame_packets(pid: u16) -> Vec<Vec<u8>> {
    let mut all = vec![report::control_mode(0x05).to_vec()];
    all.extend(
        report::per_frame_init(pid)
            .unwrap()
            .iter()
            .map(|p| p.to_vec()),
    );
    all.extend(report::colour_packets(&[RED]).iter().map(|p| p.to_vec()));
    all.push(report::apply().to_vec());
    all
}

#[test]
fn identify_takes_the_seven_v2_pids_on_interface_1_only() {
    for pid in PIDS {
        assert!(identify(&detected(pid)).supported, "{pid:04X}");
    }
    // SK650 and CK530 select a saved profile upstream, so they are not ported
    assert!(!identify(&detected(0x008D)).supported, "SK650");
    assert!(!identify(&detected(0x009F)).supported, "CK530");
    let mut wrong = detected(0x0157);
    wrong.interface = 0;
    assert!(!identify(&wrong).supported);
}

#[test]
fn firmware_string_index_1_selects_the_layout() {
    assert_eq!(report::layout_from_firmware(&firmware("13.1")), 3);
    assert_eq!(report::layout_from_firmware(&firmware("12.1")), 2);
    assert_eq!(report::layout_from_firmware(&firmware("11.1")), 1);
    assert_eq!(report::layout_from_firmware(&firmware("")), 1);
    assert_eq!(report::layout_from_firmware(&[]), 1);
}

#[test]
fn product_string_overrides_the_layout_like_upstream_serial_check() {
    assert_eq!(report::apply_product_override(1, "SK622 JP"), 3);
    assert_eq!(report::apply_product_override(1, "CK552 EU"), 2);
    assert_eq!(report::apply_product_override(2, ""), 2);
}

#[test]
fn magic_command_bytes_are_the_upstream_bytes() {
    assert_eq!(
        &report::magic(0x0C)[0..17],
        &[
            0x00, 0x56, 0x81, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x00, 0x00, 0xBB,
            0xBB, 0xBB, 0xBB
        ]
    );
}

#[test]
fn per_model_init_matches_upstream_initialize() {
    // CK552: control mode 0x80, then magic 0x01
    let ck552 = report::per_frame_init(0x007F).unwrap();
    assert_eq!(ck552.len(), 2);
    assert_eq!(&ck552[0][0..3], &[0x00, 0x41, 0x80]);
    assert_eq!(ck552[1][9], 0x01);
    // SK620: magic 0x09 only
    let sk620 = report::per_frame_init(0x0157).unwrap();
    assert_eq!(sk620.len(), 1);
    assert_eq!(sk620[0][9], 0x09);
    // SK622: six startup packets, then magic 0x09
    let sk622 = report::per_frame_init(0x0149).unwrap();
    assert_eq!(sk622.len(), 7);
    assert_eq!(sk622[0][1], 0x12);
    assert_eq!(sk622[6][9], 0x09);
    // SK652 and SK653: six startup packets, then magic 0x0C
    for pid in [0x015D, 0x01AB] {
        let sk = report::per_frame_init(pid).unwrap();
        assert_eq!(sk.len(), 7);
        assert_eq!(sk[6][9], 0x0C, "{pid:04X}");
    }
}

#[test]
fn colour_map_places_values_and_carries_193_leds() {
    let mut colours = vec![Rgb { r: 0, g: 0, b: 0 }; report::SLOTS];
    colours[0] = RED;
    colours[14] = GREEN;
    let packets = report::colour_packets(&colours);
    assert_eq!(packets.len(), 10);
    // header of the first packet, then LED 0 at data offset 24
    assert_eq!(&packets[0][1..5], &[0x56, 0x83, 0x00, 0x00]);
    assert_eq!(&packets[0][9..13], &[0x80, 0x01, 0x00, 0xC1]);
    assert_eq!(&packets[0][25..28], &[1, 2, 3]);
    // LED 14 is at linear byte 42: packet 1, data offset 6
    assert_eq!(&packets[1][1..5], &[0x56, 0x83, 0x01, 0x00]);
    assert_eq!(&packets[1][7..10], &[4, 5, 6]);
    assert_eq!(&packets[9][1..5], &[0x56, 0x83, 0x09, 0x00]);
}

#[test]
fn later_led_wins_a_shared_slot() {
    let map = report::by_value(&[0, 0], &[RED, GREEN]);
    assert_eq!(map[0].r, GREEN.r);
    assert_eq!(map.len(), report::SLOTS);
}

#[test]
fn no_save_or_profile_command_is_ever_sent() {
    for pid in PIDS {
        for p in frame_packets(pid) {
            assert_ne!(p[1], 0x52, "save command in {pid:04X}");
            if p[1] == 0x51 {
                assert_eq!(
                    p,
                    report::apply().to_vec(),
                    "only the apply packet uses 0x51 ({pid:04X})"
                );
            }
        }
    }
}

#[test]
fn initialize_reads_the_layout_and_builds_the_matching_board() {
    let mut m = CoolerMasterKeyboardV2::default();
    let mut rec = Rec {
        firmware: Some(firmware("13.1")),
        ..Default::default()
    };
    let caps = m.initialize(&detected(0x0149), &mut rec).unwrap();
    // SK622 Black JIS: 103 keys on a 17 x 7 grid
    assert_eq!(caps.layout.leds.len(), 103);
    assert_eq!((caps.layout.width, caps.layout.height), (17, 7));
    assert_eq!(
        &rec.writes[0][0..3],
        &[0x00, 0x41, 0x00],
        "firmware mode first, as upstream"
    );
}

#[test]
fn frame_sends_control_init_colours_and_apply_in_order() {
    let mut m = CoolerMasterKeyboardV2::default();
    let mut rec = Rec {
        firmware: Some(firmware("11.1")),
        ..Default::default()
    };
    m.initialize(&detected(0x0157), &mut rec).unwrap();
    rec.writes.clear();
    let colours = vec![RED; m.values.len()];
    m.frame(&colours, &mut rec).unwrap();
    // 1 control mode, 1 init packet (SK620), 10 colour packets, 1 apply
    assert_eq!(rec.writes.len(), 13);
    assert_eq!(rec.writes[0], report::control_mode(0x05).to_vec());
    assert_eq!(
        rec.writes[1],
        report::per_frame_init(0x0157).unwrap()[0].to_vec()
    );
    assert_eq!(rec.writes[2][1..4], [0x56, 0x83, 0x00]);
    assert_eq!(rec.writes[11][1..4], [0x56, 0x83, 0x09]);
    assert_eq!(rec.writes[12], report::apply().to_vec());
}

#[test]
fn mk750_uses_the_default_init_with_three_bb_bytes() {
    let init = report::per_frame_init(0x0067).unwrap();
    assert_eq!(init.len(), 1);
    assert_eq!(
        &init[0][..17],
        &[0, 0x56, 0x81, 0, 0, 1, 0, 0, 0, 0x0A, 0, 0, 0, 0xBB, 0xBB, 0xBB, 0]
    );
}
