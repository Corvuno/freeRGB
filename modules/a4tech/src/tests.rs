// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{ErrorCode, InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    feature: Vec<Vec<u8>>,
}

impl Hid for Rec {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("B820R uses feature reports only")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("colour control never reads")
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.feature.push(r.to_vec());
        Ok(r.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no reads")
    }
}

fn b820() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x09da,
        pid: 0xfa10,
        interface: 2,
        usage_page: 0xff52,
        usage: 0x0210,
        product: None,
    }
}

fn keys() -> Vec<Rgb> {
    (0..104)
        .map(|i| Rgb {
            r: (i + 1) as u8,
            g: (i * 2 + 1) as u8,
            b: (i * 3 + 1) as u8,
        })
        .collect()
}

#[test]
fn b820_and_mice_are_supported_and_other_pids_are_not() {
    assert!(crate::table::identify(&b820()).supported);
    let mut mouse = b820();
    mouse.pid = 0x37ea;
    mouse.usage_page = 0xff33;
    mouse.usage = 0x0529;
    assert!(crate::table::identify(&mouse).supported);
    let mut other = b820();
    other.pid = 0x9999;
    assert!(!crate::table::identify(&other).supported);
}

#[test]
fn wrong_usage_page_or_usage_is_not_matched() {
    let mut i = b820();
    i.usage_page = 0xff33;
    assert!(!crate::table::identify(&i).supported);
    let mut j = b820();
    j.usage = 0x0211;
    assert!(!crate::table::identify(&j).supported);
}

#[test]
fn initialize_sends_gain_control_in_two_reports() {
    let mut m = crate::A4Tech::default();
    let mut h = Rec::default();
    m.initialize(&b820(), &mut h).unwrap();
    assert_eq!(h.feature.len(), 2);
    let mut want0 = vec![0u8; 64];
    want0[..8].copy_from_slice(&[0x07, 0x03, 0x06, 0x01, 0, 0, 0, 0]);
    let mut want1 = want0.clone();
    want1[3] = 0;
    want1[8] = 0x01;
    assert_eq!(h.feature[0], want0);
    assert_eq!(h.feature[1], want1);
}

#[test]
fn frame_sends_six_reports_with_keys_split_at_58() {
    let mut m = crate::A4Tech::default();
    let mut h = Rec::default();
    m.initialize(&b820(), &mut h).unwrap();
    h.feature.clear();
    let c = keys();
    m.frame(&c, &mut h).unwrap();
    assert_eq!(h.feature.len(), 6);
    // Upstream layout: header 07 03 06 <cmd> 00 00, one byte per key from offset 6,
    // R/G/B in separate reports, and the second report of each colour starts at key 58.
    let cmds = [0x07u8, 0x08, 0x09, 0x0A, 0x0B, 0x0C];
    for (n, r) in h.feature.iter().enumerate() {
        assert_eq!(r.len(), 64);
        assert_eq!(&r[..6], &[0x07, 0x03, 0x06, cmds[n], 0, 0]);
    }
    assert_eq!(h.feature[0][6], c[0].r);
    assert_eq!(h.feature[0][63], c[57].r);
    assert_eq!(h.feature[1][6], c[58].r);
    assert_eq!(h.feature[1][6 + 45], c[103].r);
    assert_eq!(h.feature[2][6], c[0].g);
    assert_eq!(h.feature[3][6], c[58].g);
    assert_eq!(h.feature[4][6], c[0].b);
    assert_eq!(h.feature[5][6], c[58].b);
    assert!(h.feature[1][6 + 46..].iter().all(|b| *b == 0));
}

#[test]
fn frame_rejects_wrong_key_count_without_io() {
    let mut m = crate::A4Tech::default();
    m.initialize(&b820(), &mut Rec::default()).unwrap();
    assert!(m.frame(&keys()[..10], &mut Rec::default()).is_err());
}

#[test]
fn shutdown_sends_release_control() {
    let mut m = crate::A4Tech::default();
    let mut h = Rec::default();
    m.initialize(&b820(), &mut h).unwrap();
    h.feature.clear();
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.feature.len(), 2);
    assert_eq!(h.feature[1][8], 0x00);
    assert_eq!(h.feature[1][3], 0);
}

#[test]
fn unsupported_initialize_fails_without_io() {
    let mut m = crate::A4Tech::default();
    let mut i = b820();
    i.pid = 0x9999;
    let e = m.initialize(&i, &mut Rec::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
}

fn mouse(pid: u16, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x09da,
        pid,
        interface: 2,
        usage_page,
        usage,
        product: None,
    }
}

/// Each mouse's LED i must land at byte 3 * index + 8, index taken from the
/// upstream layout for that model, and nowhere else.
#[test]
fn mouse_leds_land_at_upstream_offsets() {
    let cases = [
        (mouse(0x37ea, 0xff33, 0x0529), 15usize),
        (mouse(0x79ef, 0xff33, 0x0518), 15),
        (mouse(0x3666, 0xff33, 0x053d), 15),
        (mouse(0x39b6, 0xff33, 0x054d), 15),
        (mouse(0xfa60, 0xfff2, 0x6009), 10),
    ];
    for (info, n) in cases {
        assert!(crate::table::identify(&info).supported, "{:x}", info.pid);
        let mut m = crate::A4Tech::default();
        let mut h = Rec::default();
        let caps = m.initialize(&info, &mut h).unwrap();
        assert_eq!(caps.layout.leds.len(), n, "{:x}", info.pid);
        h.feature.clear();
        // Distinct colour per slot so every byte is traceable.
        let colours: Vec<Rgb> = (0..n)
            .map(|k| Rgb {
                r: (k + 1) as u8,
                g: (k + 17) as u8,
                b: (k + 33) as u8,
            })
            .collect();
        m.frame(&colours, &mut h).unwrap();
        assert_eq!(h.feature.len(), 1);
        let p = &h.feature[0];
        assert_eq!(p.len(), 64);
        assert_eq!(&p[..4], &[0x07, 0x03, 0x06, 0x02]);
        let idx = crate::mouse::led_indices(crate::mouse::layout(info.pid).unwrap());
        let mut written = std::collections::BTreeSet::new();
        for (k, ix) in idx.iter().enumerate() {
            let off = 3 * (*ix as usize) + 8;
            assert_eq!(p[off], colours[k].r, "pid {:x} led {k}", info.pid);
            assert_eq!(p[off + 1], colours[k].g);
            assert_eq!(p[off + 2], colours[k].b);
            written.insert(off);
        }
        // No other byte after the header is touched.
        for (b, v) in p.iter().enumerate().skip(8) {
            if !written.contains(&(b - 2)) && !written.contains(&(b - 1)) && !written.contains(&b) {
                assert_eq!(*v, 0, "pid {:x} byte {b}", info.pid);
            }
        }
    }
}

#[test]
fn w60_layout_matches_upstream_zones() {
    let z = crate::mouse::layout(0x37ea).unwrap();
    assert_eq!(z[0], ("Scroll Wheel", &[14u8][..]));
    assert_eq!(z[1].1, &[0u8, 1, 2, 9, 3, 4, 5, 6][..]);
    assert_eq!(z[3].1, &[8u8, 7, 13, 12, 11][..]);
}

#[test]
fn mouse_shutdown_sends_no_release_packet() {
    let mut m = crate::A4Tech::default();
    let mut h = Rec::default();
    m.initialize(&mouse(0x37ea, 0xff33, 0x0529), &mut h)
        .unwrap();
    h.feature.clear();
    m.shutdown(None, &mut h).unwrap();
    assert!(h.feature.is_empty());
}
