// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report::{self, Status, PACKET};
use crate::table::identify;
use crate::CoolerMasterMousemat;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    reply: Option<Vec<u8>>,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, n: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        match self.reply.clone() {
            Some(r) => Ok(r),
            None => Ok(vec![0; n]),
        }
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream mousepad uses hid_write only")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn iface(vid: u16, pid: u16, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface: 0,
        usage_page,
        usage,
        product: None,
    }
}

#[test]
fn identify_takes_the_three_upstream_pids_on_usage_page_ff00() {
    for pid in [0x0105, 0x0107, 0x0109] {
        assert!(
            identify(&iface(0x2516, pid, 0xFF00, 1)).supported,
            "{pid:04X}"
        );
    }
    assert!(
        !identify(&iface(0x2516, 0x0101, 0xFF00, 1)).supported,
        "MM711 is a mouse"
    );
    assert!(!identify(&iface(0x2516, 0x0105, 0xFF01, 1)).supported);
}

#[test]
fn status_request_is_the_upstream_bytes() {
    let r = report::status_request();
    assert_eq!(&r[0..2], &[0x00, 0x07]);
    assert!(r[2..].iter().all(|b| *b == 0));
}

#[test]
fn status_reply_parses_mode_colour_and_speed_index() {
    let mut reply = [0u8; PACKET];
    reply[0] = 0x80;
    reply[1] = 0x05;
    reply[2] = 1; // static
    reply[3] = 10;
    reply[4] = 20;
    reply[5] = 30;
    reply[6] = 0x80; // speed value: indices 0..=4 are >= 0x80
    assert_eq!(
        report::parse_status(&reply),
        Some(Status {
            mode: 1,
            colour: Rgb {
                r: 10,
                g: 20,
                b: 30
            },
            speed: 4,
        })
    );
    reply[0] = 0x00;
    assert_eq!(report::parse_status(&reply), None);
}

#[test]
fn speed_index_is_capped_at_fastest() {
    let mut reply = [0u8; PACKET];
    reply[0] = 0x80;
    reply[1] = 0x05;
    reply[6] = 0x00; // every entry is >= 0x00, so the cap decides
    assert_eq!(
        report::parse_status(&reply).unwrap().speed,
        report::SPEED_FASTEST
    );
}

#[test]
fn static_update_puts_mode_row_colour_and_speed_in_place() {
    let p = report::update(1, 4, Rgb { r: 1, g: 2, b: 3 });
    // mode row 01 04 FF 00 FF 00 at bytes 1..=6, then colour at 3..=5 and speed at 6
    assert_eq!(&p[1..3], &[0x01, 0x04]);
    assert_eq!(
        &p[3..7],
        &[
            1, 2, 3, // speed index 4 (normal) is 0x80 in SPEED_MODE_DATA
            0x80
        ]
    );
}

#[test]
fn random_mode_writes_the_speed_at_byte_three() {
    // Colour Cycle (4): byte 3 holds the speed value, the colour is not written
    let p = report::update(4, 0, Rgb { r: 9, g: 9, b: 9 });
    assert_eq!(p[1], 0x04);
    assert_eq!(p[3], 0xFF);
    assert_eq!(p[4], 0x00);
}

#[test]
fn failed_status_falls_back_to_colour_cycle_white_normal() {
    let mut m = CoolerMasterMousemat::default();
    let mut rec = Rec::default();
    m.initialize(&iface(0x2516, 0x0107, 0xFF00, 1), &mut rec)
        .unwrap();
    m.frame(&[Rgb { r: 5, g: 5, b: 5 }], &mut rec).unwrap();
    let last = rec.writes.last().unwrap();
    assert_eq!(last[1], 0x01, "direct colour forces Static");
    assert_eq!(&last[3..6], &[5, 5, 5]);
}

#[test]
fn frame_is_one_write_and_never_a_save_packet() {
    let mut m = CoolerMasterMousemat::default();
    let mut rec = Rec {
        writes: vec![],
        reply: Some({
            let mut r = [0u8; PACKET];
            r[0] = 0x80;
            r[1] = 0x05;
            r[2] = 1;
            r[6] = 0x40;
            r.to_vec()
        }),
    };
    let caps = m
        .initialize(&iface(0x2516, 0x0105, 0xFF00, 1), &mut rec)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), 1);
    let before = rec.writes.len();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }], &mut rec).unwrap();
    assert_eq!(rec.writes.len(), before + 1);
    assert!(rec
        .writes
        .iter()
        .all(|w| !w.starts_with(&[0x00, 0x50, 0x55])));
    assert!(m
        .frame(
            &[Rgb { r: 0, g: 0, b: 0 }, Rgb { r: 0, g: 0, b: 0 }],
            &mut rec
        )
        .is_err());
}
