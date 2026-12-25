// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{ErrorCode, InterfaceInfo, ModuleError};

#[derive(Default)]
struct Rec {
    writes: Vec<Vec<u8>>,
    delays: usize,
}

impl Hid for Rec {
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(r.to_vec());
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("colour control never reads")
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reports")
    }
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        assert_eq!(ms, 2);
        self.delays += 1;
        Ok(())
    }
}

fn info(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x3061,
        pid,
        interface: 3,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

/// Expected bytes written from the upstream packet layout: colour `n` is
/// stored as G, R, B at byte 3n, and report `k` has command `cmd` in byte 1
/// and its data from byte 2 onward.
fn expected(cmd: u8, grb: &[u8], start: usize, len: usize) -> Vec<u8> {
    let mut r = vec![0u8; 65];
    r[1] = cmd;
    r[2..2 + len].copy_from_slice(&grb[start..start + len]);
    r
}

fn colours(n: usize) -> Vec<Rgb> {
    (0..n)
        .map(|i| Rgb {
            r: (i * 3 + 1) as u8,
            g: (i * 5 + 2) as u8,
            b: (i * 7 + 3) as u8,
        })
        .collect()
}

fn grb_bytes(c: &[Rgb]) -> Vec<u8> {
    c.iter().flat_map(|x| [x.g, x.r, x.b]).collect()
}

#[test]
fn identifies_only_the_direct_pids_on_interface_3() {
    for pid in [0x4700, 0x4701, 0x4770, 0x4771, 0x4772] {
        assert!(crate::table::identify(&info(pid)).supported, "{pid:x}");
    }
    for pid in [0x4710, 0x4711, 0x4712] {
        let id = crate::table::identify(&info(pid));
        assert!(!id.supported, "{pid:x} must stay unsupported");
    }
    let mut wrong_if = info(0x4700);
    wrong_if.interface = 1;
    assert!(!crate::table::identify(&wrong_if).supported);
    assert!(!crate::table::identify(&info(0x9999)).supported);
}

#[test]
fn dial_sends_four_leds_and_zeros_the_rest() {
    let mut m = crate::GaiZhongGai::default();
    let mut h = Rec::default();
    let c = m.initialize(&info(0x4720), &mut h).unwrap();
    assert_eq!(c.layout.leds.len(), 4);
    let colors = colours(4);
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    let mut wanted = expected(0x10, &grb_bytes(&colors), 0, 12);
    wanted.resize(65, 0);
    assert_eq!(h.writes[0], wanted);
}

#[test]
fn leds_match_upstream_setup_zones() {
    let leds = |pid| crate::table::direct_leds(pid).unwrap();
    assert_eq!(leds(0x4700), 68);
    assert_eq!(leds(0x4701), 42);
    assert_eq!(leds(0x4770), 88);
    assert_eq!(leds(0x4771), 85);
    assert_eq!(leds(0x4772), 88);
}

#[test]
fn sixty_eight_pro_frame_matches_upstream_packets() {
    let mut m = crate::GaiZhongGai::default();
    let mut h = Rec::default();
    m.initialize(&info(0x4700), &mut h).unwrap();
    let c = colours(68);
    m.frame(&c, &mut h).unwrap();
    let g = grb_bytes(&c);
    assert_eq!(h.writes.len(), 4);
    assert_eq!(h.writes[0], expected(0x10, &g, 0, 63));
    assert_eq!(h.writes[1], expected(0x11, &g, 63, 63));
    assert_eq!(h.writes[2], expected(0x12, &g, 126, 63));
    // Last report carries 15 data bytes, the rest stays zero.
    assert_eq!(h.writes[3], expected(0x13, &g, 189, 15));
    assert!(h.writes[3][17..].iter().all(|b| *b == 0));
    assert_eq!(h.delays, 3);
}

#[test]
fn forty_two_pro_and_seventeen_pro_frames_match_upstream() {
    let mut m = crate::GaiZhongGai::default();
    let mut h = Rec::default();
    m.initialize(&info(0x4701), &mut h).unwrap();
    let c = colours(42);
    m.frame(&c, &mut h).unwrap();
    let g = grb_bytes(&c);
    assert_eq!(
        h.writes,
        vec![expected(0x10, &g, 0, 63), expected(0x11, &g, 63, 63)]
    );

    let mut m = crate::GaiZhongGai::default();
    let mut h = Rec::default();
    m.initialize(&info(0x4771), &mut h).unwrap();
    let c = colours(85);
    m.frame(&c, &mut h).unwrap();
    let g = grb_bytes(&c);
    assert_eq!(h.writes, vec![expected(0x10, &g, 204, 51)]);
    assert_eq!(h.delays, 0);
}

#[test]
fn seventeen_touch_and_twenty_pro_send_one_sixty_byte_report() {
    for pid in [0x4770, 0x4772] {
        let mut m = crate::GaiZhongGai::default();
        let mut h = Rec::default();
        m.initialize(&info(pid), &mut h).unwrap();
        let c = colours(88);
        m.frame(&c, &mut h).unwrap();
        assert_eq!(h.writes, vec![expected(0x10, &grb_bytes(&c), 204, 60)]);
    }
}

#[test]
fn frame_rejects_wrong_led_count_without_io() {
    struct Fail;
    impl Hid for Fail {
        fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("no I/O on a bad frame")
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            panic!()
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!()
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!()
        }
    }
    let mut m = crate::GaiZhongGai::default();
    m.initialize(&info(0x4700), &mut Rec::default()).unwrap();
    assert!(m.frame(&colours(10), &mut Fail).is_err());
}

#[test]
fn shutdown_restores_built_in_effect_with_one_report() {
    let mut m = crate::GaiZhongGai::default();
    let mut h = Rec::default();
    m.initialize(&info(0x4700), &mut h).unwrap();
    m.shutdown(None, &mut h).unwrap();
    let mut want = vec![0u8; 65];
    want[1] = 0xFF;
    assert_eq!(h.writes, vec![want]);
}

#[test]
fn unsupported_devices_fail_without_io() {
    struct Fake;
    impl Hid for Fake {
        fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("no device I/O for unsupported devices")
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            panic!()
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!()
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!()
        }
    }
    let mut m = crate::GaiZhongGai::default();
    let e = m.initialize(&info(0x4710), &mut Fake).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(m.frame(&[], &mut Fake).is_err());
}
