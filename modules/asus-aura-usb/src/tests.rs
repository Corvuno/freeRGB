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
    fn read(&mut self, len: usize, timeout: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads += 1;
        if timeout == 0 {
            return Ok(vec![]); // nothing left over
        }
        let mut reply = vec![0; len];
        match self.writes.last().map(|w| w[1]) {
            Some(0x82) => reply[1] = 0x02,
            Some(0xb0) => {
                reply[1] = 0x30;
                reply[6] = self.headers;
            }
            Some(0x12 | 0x40) => reply[4..6].copy_from_slice(&self.layout),
            _ => {}
        }
        Ok(reply)
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![0; len])
    }
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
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
    // The Cerberus and the Sagaris only take saved settings.
    for (vid, pid) in [(0x195d, 0x2047), (0x0b05, 0x1835)] {
        let i = InterfaceInfo { vid, ..iface(pid) };
        assert!(!table::identify(&i).supported, "{pid:04x}");
    }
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
        t::CLAYMORE_NO_NUMPAD,
        t::CLAYMORE_NUMPAD_RIGHT,
        t::CLAYMORE_NUMPAD_LEFT,
    ] {
        for l in layouts {
            assert!(l
                .keys
                .iter()
                .all(|k| u16::from(k.1) < l.width && u16::from(k.2) < l.height));
        }
    }
}

fn at(pid: u16, interface: i32, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        interface,
        usage_page,
        usage,
        ..iface(pid)
    }
}

fn run(i: &InterfaceInfo, leds: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let (mut module, mut hid) = (AsusAuraUsb::default(), Fake::default());
    let caps = module.initialize(i, &mut hid).unwrap();
    assert_eq!(caps.layout.leds.len(), leds);
    let start = std::mem::take(&mut hid.writes);
    module
        .frame(&vec![Rgb::new(1, 2, 3); leds], &mut hid)
        .unwrap();
    assert!(module.frame(&[], &mut hid).is_err());
    (start, hid.writes)
}

#[test]
fn ally_init_brightness_and_colours() {
    let (start, frame) = run(&at(0x1abe, 2, 0xff31, 0x76), 4);
    assert_eq!(start.len(), 3);
    assert_eq!(start[0][..2], [0x5d, 0xb9]);
    assert_eq!(&start[1][..15], b"]ASUS Tech.Inc.");
    assert_eq!(start[2][..5], [0x5a, 0xba, 0xc5, 0xc4, 3]);
    assert_eq!(frame[0].len(), 64);
    assert_eq!(frame[0][..10], [0x5a, 0xd1, 0x08, 0x0c, 1, 2, 3, 1, 2, 3]);
}

#[test]
fn coolers_select_direct_and_send_their_leds() {
    let (start, frame) = run(&at(0x18ae, 0, 0xff72, 0xa1), 5);
    assert_eq!(start[0][..6], [0xec, 0x3b, 0, 0x22, 0xff, 0]);
    assert_eq!(frame[0][..8], [0xec, 0x40, 0x80, 0, 5, 1, 2, 3]);
    let (start, frame) = run(&at(0x879e, 0, 0x00ff, 1), 4);
    assert_eq!(start[0][..5], [0xec, 0x3b, 0, 0xff, 0]);
    assert_eq!(frame[0][..5], [0xec, 0x40, 0, 0xff, 4]);
    assert_eq!(frame[0][14..21], [1, 2, 3, 0x77, 0x10, 0xf3, 0]);
}

#[test]
fn gen1_mice_use_live_writes_only() {
    let (start, frame) = run(&at(0x1824, 1, 0x0008, 1), 3);
    assert!(start.is_empty());
    assert_eq!(frame[0].len(), 33);
    assert_eq!(frame[0][..7], [0x10, 0, 0xf0, 0, 1, 2, 3]);
    let (start, frame) = run(&at(0x185b, 1, 0x0008, 1), 1);
    assert_eq!(start[0], [0x0c, 0xc4, 0x0f, 0, 0x19, 1, 0, 0, 0]);
    assert_eq!(frame[2], [0x0c, 0xc4, 0x0f, 0, 0x1e, 3, 0, 0, 0]);
    // never the profile write
    assert!(start.iter().chain(&frame).all(|w| w[1] != 0xde));
}

#[test]
fn lc_iii_without_a_configuration_table_is_refused() {
    let (mut module, mut hid) = (AsusAuraUsb::default(), Fake::default());
    // The fake reports no fixed LEDs.
    assert!(module
        .initialize(&at(0x1b29, 0, 0xff72, 0xa1), &mut hid)
        .is_err());
}

#[test]
fn claymore_takes_and_returns_control_and_never_saves() {
    for (answer, leds) in [([0, 0], 88), ([0, 1], 105), ([1, 1], 105)] {
        let mut m = AsusAuraUsb::default();
        let mut h = Fake {
            layout: answer,
            ..Fake::default()
        };
        let caps = m.initialize(&iface(0x184d), &mut h).unwrap();
        caps.layout.validate().unwrap();
        assert_eq!(caps.layout.leds.len(), leds, "{answer:?}");
        let start: Vec<_> = h.writes.iter().map(|w| [w[0], w[1], w[2]]).collect();
        assert_eq!(start, [[0, 0x40, 0x60], [0, 0x41, 1], [0, 0x41, 3]]);
        h.writes.clear();
        m.frame(&vec![Rgb { r: 9, g: 8, b: 7 }; leds], &mut h)
            .unwrap();
        assert!(h.writes.iter().all(|w| w[1..3] == [0xc0, 0x81]));
        h.writes.clear();
        m.shutdown(None, &mut h).unwrap();
        assert_eq!(h.writes.len(), 1);
        assert_eq!(h.writes[0][..4], [0, 0x41, 0, 0]);
    }
}
