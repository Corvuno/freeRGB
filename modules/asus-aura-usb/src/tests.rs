// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;
fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x0b05,
        pid,
        interface: 1,
        usage_page: 0xff00,
        usage: 1,
        product: None,
    }
}
#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    headers: u8,
    reads: usize,
    layout: [u8; 2],
}
impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads += 1;
        let mut reply = vec![0; len];
        match self.writes.last().map(|w| w[1]) {
            Some(0x82) => reply[1] = 0x02,
            Some(0xb0) => {
                reply[1] = 0x30;
                reply[6] = self.headers;
            }
            Some(0x12) => reply[4..6].copy_from_slice(&self.layout),
            _ => {}
        }
        Ok(reply)
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}
#[test]
fn inventory_excludes_builtin() {
    assert!(devices_table::DETECTORS.iter().all(|d| d.pid != 0x19af));
    assert_eq!(devices_table::DETECTORS.len(), 100);
}
#[test]
fn only_ported_controllers_are_supported() {
    for pid in [0x1867, 0x1889, 0x190c, 0x1a05] {
        assert!(table::identify(&iface(pid)).supported, "{pid:04x}");
    }
    // The Claymore stays unported.
    assert!(!table::identify(&iface(0x184d)).supported);
    let mut other = iface(0x190c);
    other.interface = 0;
    let mut hid = Fake::default();
    assert!(AsusAuraUsb::default().initialize(&other, &mut hid).is_err());
    assert!(hid.writes.is_empty());
}
#[test]
fn headers_get_direct_mode_then_colours() {
    let mut m = AsusAuraUsb::default();
    let mut h = Fake {
        headers: 2,
        ..Fake::default()
    };
    let caps = m.initialize(&iface(0x1867), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 240);
    assert_eq!(h.writes.len(), 4);
    assert_eq!(&h.writes[2][..5], &[0xec, 0x3b, 0, 0, 0xff]);
    assert_eq!(&h.writes[3][..5], &[0xec, 0x3b, 1, 0, 0xff]);
    h.writes.clear();
    m.frame(&vec![Rgb { r: 1, g: 2, b: 3 }; 240], &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 12);
    assert_eq!(&h.writes[0][..8], &[0xec, 0x40, 0, 0, 20, 1, 2, 3]);
    assert_eq!(&h.writes[5][..5], &[0xec, 0x40, 0x80, 100, 20]);
    assert_eq!(&h.writes[11][..5], &[0xec, 0x40, 0x81, 100, 20]);
}
#[test]
fn long_headers_use_the_overflow_flag() {
    let p = report::direct_packets(1, &[Rgb::default(); 300]);
    assert_eq!(&p[12][..5], &[0xec, 0x40, 1, 240, 20]);
    assert_eq!(&p[13][..5], &[0xec, 0x40, 0x11, 4, 20]);
    assert_eq!(&p[14][..5], &[0xec, 0x40, 0x91, 24, 20]);
}
#[test]
fn scope_tkl_frame_and_layout() {
    let mut m = AsusAuraUsb::default();
    let mut h = Fake::default();
    let caps = m.initialize(&iface(0x190c), &mut h).unwrap();
    assert!(h.writes.is_empty());
    assert_eq!(caps.layout.leds.len(), 114);
    for led in &caps.layout.leds {
        assert!(led.pos.0 < caps.layout.width && led.pos.1 < caps.layout.height);
    }
    m.frame(&vec![Rgb { r: 9, g: 8, b: 7 }; 114], &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 8);
    assert_eq!(&h.writes[0][..9], &[0, 0xc0, 0x81, 120, 0, 0, 9, 8, 7]);
    assert_eq!(h.writes[7][3], 15);
    // 114 keys leave nine in the last report, the rest is filled with 0xFF
    assert!(h.writes[7][5 + 9 * 4..].iter().all(|&b| b == 0xff));
    assert_eq!(h.reads, 1);
}
#[test]
fn tuf_keyboard_asks_for_its_layout_and_never_saves() {
    let mut m = AsusAuraUsb::default();
    let mut h = Fake {
        layout: [2, 3],
        ..Fake::default()
    };
    // Strix Flare, German (203): not listed, falls back to UK.
    let caps = m.initialize(&iface(0x1875), &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    assert_eq!(&h.writes[0][..3], &[0, 0x12, 0x12]);
    assert_eq!(caps.layout.leds.len(), 108);
    h.writes.clear();
    m.frame(&vec![Rgb { r: 9, g: 8, b: 7 }; 108], &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 8);
    assert_eq!(&h.writes[0][..9], &[0, 0xc0, 0x81, 15, 0, 0, 9, 8, 7]);
    assert_eq!(h.writes[7][3], 3);
    assert!(h.writes.iter().all(|w| w[1] == 0xc0));
}
#[test]
fn tuf_k1_uses_interface_two_and_no_key_codes() {
    let mut i = iface(0x1945);
    assert!(!table::identify(&i).supported);
    i.interface = 2;
    let mut m = AsusAuraUsb::default();
    let mut h = Fake::default();
    let caps = m.initialize(&i, &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 5);
    h.writes.clear();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }; 5], &mut h).unwrap();
    assert_eq!(
        &h.writes[0][..13],
        &[0, 0xc0, 0x81, 5, 0, 0, 1, 2, 3, 0, 1, 2, 3]
    );
}
#[test]
fn every_tuf_layout_is_usable() {
    use tuf_layouts as t;
    for layouts in [
        t::TUFK7,
        t::ROG_AZOTH,
        t::ROG_STRIX_SCOPE,
        t::ROG_STRIX_SCOPE_II,
        t::ROG_STRIX_SCOPE_II96_RX_WIRELESS,
        t::ROG_STRIX_SCOPE_II96_WIRELESS,
        t::ROG_STRIX_FLARE,
        t::ROG_STRIX_FLARE_II,
        t::ROG_STRIX_FLARE_II_ANIMATE,
        t::FALCHION,
        t::TUF_K1,
        t::TUFK3_GAMING_GEN2,
    ] {
        for l in layouts {
            assert!(l
                .keys
                .iter()
                .all(|k| u16::from(k.1) < l.width && u16::from(k.2) < l.height));
        }
    }
}
