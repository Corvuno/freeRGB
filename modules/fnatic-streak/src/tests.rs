// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[test]
fn inventory_is_complete() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 3);
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.vid == 0x2f0e && d.interface == 1));
}

fn info(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x2f0e,
        pid,
        interface: 1,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[derive(Default)]
struct Rec(Vec<Vec<u8>>);

impl Hid for Rec {
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.0.push(r.to_vec());
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        Ok(r.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
}

#[test]
fn full_streak_claims_124_leds_and_65_one() {
    let mut m = crate::A::default();
    let mut h = Rec::default();
    let caps = m.initialize(&info(0x0101), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 124);
    let mut m = crate::A::default();
    let caps = m.initialize(&info(0x0105), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 1);
    m.frame(&[Rgb { r: 9, g: 8, b: 7 }], &mut h).unwrap();
    assert_eq!(h.0.len(), 1);
    let p = &h.0[0];
    assert_eq!(p.len(), 64);
    assert_eq!(&p[..10], &[0x0F, 0x15, 0, 0, 0, 0, 0, 0x0F, 0x03, 0xFF]);
    assert_eq!(&p[24..29], &[0xFF, 9, 8, 7, 0]);
}

#[test]
fn frame_sends_seven_packets_for_full_and_six_for_mini() {
    let mut m = crate::A::default();
    let mut h = Rec::default();
    m.initialize(&info(0x0101), &mut h).unwrap();
    m.frame(&vec![Rgb { r: 9, g: 8, b: 7 }; 124], &mut h)
        .unwrap();
    assert_eq!(h.0.len(), 7);
    assert_eq!(&h.0[0][8..11], [0x0f, 0x03, 9]);

    let mut m = crate::A::default();
    let mut h = Rec::default();
    m.initialize(&info(0x0102), &mut h).unwrap();
    m.frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 106], &mut h)
        .unwrap();
    assert_eq!(h.0.len(), 6);
}

#[test]
fn keepalive_only_when_no_frame_in_tick_window() {
    let mut m = crate::A::default();
    let mut h = Rec::default();
    m.initialize(&info(0x0101), &mut h).unwrap();
    m.tick(&mut h).unwrap();
    assert_eq!(h.0.len(), 1);
    assert_eq!(h.0[0][1], 0x07);
    m.frame(&vec![Rgb { r: 0, g: 0, b: 0 }; 124], &mut h)
        .unwrap();
    let before = h.0.len();
    m.tick(&mut h).unwrap();
    assert_eq!(h.0.len(), before, "no keepalive right after a frame");
}

#[test]
fn layouts_are_valid() {
    use freergb_core::{Led, LedLayout};
    for (leds, width, pos) in [
        (
            124usize,
            crate::layout::FULL_WIDTH,
            &crate::layout::FULL[..],
        ),
        (
            106usize,
            crate::layout::MINI_WIDTH,
            &crate::layout::MINI[..],
        ),
    ] {
        let layout = LedLayout {
            width,
            height: crate::layout::HEIGHT,
            leds: (0..leds)
                .map(|n| Led {
                    name: format!("Key {n}"),
                    pos: pos[n],
                })
                .collect(),
        };
        assert!(layout.validate().is_ok());
    }
}
