// SPDX-License-Identifier: GPL-2.0-or-later
use crate::report::{self, PACKET};
use crate::table::{identify, model, Model};
use crate::CoolerMasterMouse;
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    reads: usize,
}
impl Hid for Rec {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, n: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads += 1;
        Ok(vec![0; n])
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("upstream mouse uses hid_write only")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reads")
    }
}

fn iface(vid: u16, pid: u16, interface: i32, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface,
        usage_page,
        usage,
        product: None,
    }
}

fn detected(pid: u16) -> InterfaceInfo {
    iface(0x2516, pid, 1, 0xFF00, 1)
}

#[test]
fn identify_takes_the_three_upstream_pids_on_interface_1() {
    for pid in [0x0065, 0x0141, 0x0165, 0x0101] {
        assert!(identify(&detected(pid)).supported, "{pid:04X}");
    }
    assert!(model(0x0065).is_some());
    // MM531 (0x0097) is commented out upstream
    assert!(!identify(&detected(0x0097)).supported);
    // other interface, usage or VID are not this detector
    assert!(!identify(&iface(0x2516, 0x0065, 0, 0xFF00, 1)).supported);
    assert!(!identify(&iface(0x2516, 0x0065, 1, 0xFF01, 1)).supported);
    assert!(!identify(&iface(0x1234, 0x0065, 1, 0xFF00, 1)).supported);
}

#[test]
fn init_packet_is_the_upstream_bytes() {
    let p = report::init();
    assert_eq!(p.len(), PACKET);
    assert_eq!(&p[0..3], &[0x00, 0x41, 0x80]);
    assert!(p[3..].iter().all(|b| *b == 0));
}

#[test]
fn mm530_direct_colours_land_at_upstream_positions() {
    let p = report::direct(
        Model::Mm530,
        Rgb { r: 1, g: 2, b: 3 },
        Rgb { r: 4, g: 5, b: 6 },
        Rgb { r: 7, g: 8, b: 9 },
    );
    assert_eq!(&p[0..3], &[0x00, 0x51, 0xA8]);
    // wheel at red, green, blue (11, 12, 13)
    assert_eq!(&p[11..14], &[1, 2, 3]);
    // buttons at mode, speed, NFI_1 (5, 6, 7)
    assert_eq!(&p[5..8], &[4, 5, 6]);
    // logo at NFI_2, NFI_3, brightness (8, 9, 10)
    assert_eq!(&p[8..11], &[7, 8, 9]);
}

#[test]
fn mm7xx_direct_colours_use_the_7xx_positions() {
    let p = report::direct(
        Model::Mm7xx,
        Rgb { r: 1, g: 2, b: 3 },
        Rgb { r: 0, g: 0, b: 0 },
        Rgb { r: 7, g: 8, b: 9 },
    );
    // buttons (black) at red, green, blue
    assert_eq!(&p[11..14], &[0, 0, 0]);
    // wheel at mode, speed, NFI_1
    assert_eq!(&p[5..8], &[1, 2, 3]);
    assert_eq!(&p[8..11], &[7, 8, 9]);
}

#[test]
fn initialize_writes_init_then_reads_and_never_sends_the_save_packet() {
    let mut m = CoolerMasterMouse::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&detected(0x0065), &mut rec).unwrap();
    assert_eq!(caps.layout.leds.len(), 3);
    assert_eq!(rec.writes[0], report::init().to_vec());
    assert_eq!(rec.writes.len(), 4);
    assert_eq!(rec.reads, 4);
    m.frame(&[Rgb { r: 1, g: 1, b: 1 }; 3], &mut rec).unwrap();
    assert!(
        rec.writes
            .iter()
            .all(|w| !w.starts_with(&[0x00, 0x50, 0x55])),
        "save packet is never sent"
    );
    assert_eq!(rec.writes.len(), 5);
}

#[test]
fn mm711_uses_its_own_led_names_and_the_7xx_byte_positions() {
    let mut m = CoolerMasterMouse::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&detected(0x0101), &mut rec).unwrap();
    let names: Vec<_> = caps.layout.leds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Scroll Wheel LED", "Logo LED"]);
    m.frame(
        &[Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 7, g: 8, b: 9 }],
        &mut rec,
    )
    .unwrap();
    let p = rec.writes.last().unwrap();
    assert_eq!(&p[5..8], &[1, 2, 3]);
    assert_eq!(&p[8..11], &[7, 8, 9]);
    assert_eq!(&p[11..14], &[0, 0, 0]);
}

#[test]
fn mm720_has_two_leds_and_refuses_a_three_colour_frame() {
    let mut m = CoolerMasterMouse::default();
    let mut rec = Rec::default();
    let caps = m.initialize(&detected(0x0141), &mut rec).unwrap();
    let names: Vec<_> = caps.layout.leds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Scroll Wheel", "Logo"]);
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 3], &mut rec).is_err());
    m.frame(
        &[Rgb { r: 1, g: 0, b: 0 }, Rgb { r: 0, g: 1, b: 0 }],
        &mut rec,
    )
    .unwrap();
}

#[test]
fn opening_enters_custom_mode_except_on_the_mm711() {
    for (pid, command) in [(0x0065, 0x2C), (0x0141, 0x2B), (0x0165, 0x2B)] {
        let mut h = Rec::default();
        CoolerMasterMouse::default()
            .initialize(&detected(pid), &mut h)
            .unwrap();
        assert_eq!(h.writes.len(), 4, "{pid:04X}");
        assert_eq!(&h.writes[1][..3], &[0, 0x51, 0x30]);
        assert_eq!(&h.writes[2][..3], &[0, 0x51, command]);
        assert_eq!(&h.writes[2][5..11], &[0xB0, 0, 0x20, 0xFF, 0xFF, 0xFF]);
        assert!(h.writes[2][11..17].iter().all(|b| *b == 0));
        assert!(h.writes[2][17..].iter().all(|b| *b == 0xFF));
        assert_eq!(&h.writes[3][..6], &[0, 0x51, 0x28, 0, 0, 0xB0]);
    }
    let mut h = Rec::default();
    CoolerMasterMouse::default()
        .initialize(&detected(0x0101), &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 1);
}
