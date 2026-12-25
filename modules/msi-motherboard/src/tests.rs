// SPDX-License-Identifier: GPL-2.0-or-later
//! The expected reports in `tests/data/upstream.txt` come from OpenRGB's own
//! controllers (scripts/openrgb/record-msi-motherboard.mjs). Simulation only.
use crate::devices_table::{BOARDS_162, BOARDS_185, DETECTORS};
use crate::report::{ENABLE_PER_LED, PER_LED_LEN};
use crate::table::{board, locked, Board, Direct, PID_112};
use crate::MsiMotherboard;
use freergb_core::Rgb;
use freergb_module_api::probe::Hid as ProbeHid;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{Capabilities, InterfaceInfo, ModuleError, Restore};
use std::collections::HashMap;

const UPSTREAM: &str = include_str!("../tests/data/upstream.txt");

fn upstream() -> HashMap<(u16, &'static str), Vec<u8>> {
    let hex = |s: &str| {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    };
    UPSTREAM
        .lines()
        .map(|line| {
            let mut parts = line.split(' ');
            let pid = u16::from_str_radix(parts.next().unwrap(), 16).unwrap();
            ((pid, parts.next().unwrap()), hex(parts.next().unwrap()))
        })
        .collect()
}

/// Same settings as in the recording script.
fn board_settings(len: usize) -> Vec<u8> {
    let mut p: Vec<u8> = (0..len).map(|i| (i * 5 + 3) as u8 & 0x27).collect();
    p[0] = 0x52;
    p[len - 1] = 0;
    p
}

fn colors(count: usize) -> Vec<Rgb> {
    (0..count)
        .map(|i| Rgb {
            r: (i * 7 + 1) as u8,
            g: (i * 13 + 2) as u8,
            b: (i * 29 + 3) as u8,
        })
        .collect()
}

struct Fake {
    settings: Vec<u8>,
    aprom: Vec<u8>,
    writes: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
    fail: bool,
}

impl Fake {
    fn new(len: usize) -> Self {
        Fake {
            settings: board_settings(len),
            aprom: vec![0x01, 0x5A, 0x25, 0],
            writes: Vec::new(),
            features: Vec::new(),
            fail: false,
        }
    }
}

impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, timeout_ms: i32) -> Result<Vec<u8>, ModuleError> {
        assert!(timeout_ms > 0, "upstream waits for the answer");
        Ok(self.aprom.clone())
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        if self.fail {
            return Err(crate::err("simulated failure"));
        }
        Ok(b.len())
    }
    fn get_feature(&mut self, prefix: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        assert_eq!(prefix, [0x52]);
        Ok(self.settings[..self.settings.len().min(len)].to_vec())
    }
}

struct Serial(Option<&'static str>);

impl ProbeHid for Serial {
    fn serial_string(&mut self) -> Result<Option<String>, ModuleError> {
        Ok(self.0.map(Into::into))
    }
    fn product_string(&mut self) -> Result<Option<String>, ModuleError> {
        panic!("not permitted by the probe policy")
    }
    fn feature(&mut self, _: u8, _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("not permitted by the probe policy")
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x1462,
        pid,
        interface: 0,
        usage_page: 0x0001,
        usage: 0,
        product: None,
    }
}

fn common() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x0DB0,
        ..iface(0x0076)
    }
}

/// Starts a board by its real product ID, also those behind the common ID.
fn start(pid: u16, hid: &mut Fake) -> Result<(MsiMotherboard, Capabilities), ModuleError> {
    let mut m = MsiMotherboard::default();
    let direct = m.identify(&iface(pid)).supported;
    let i = if direct { iface(pid) } else { common() };
    if !direct {
        m.common_pid = Some(pid);
    }
    let caps = m.initialize(&i, hid)?;
    Ok((m, caps))
}

fn supported_boards() -> Vec<(u16, Board)> {
    [PID_112]
        .into_iter()
        .chain(BOARDS_162.iter().map(|b| b.pid))
        .chain(BOARDS_185.iter().map(|b| b.pid))
        .filter_map(|pid| board(pid).ok().map(|b| (pid, b)))
        .collect()
}

#[test]
fn every_board_sends_what_openrgb_sends() {
    let upstream = upstream();
    let boards = supported_boards();
    // Every recorded board is supported and every supported board is recorded.
    let recorded = upstream.keys().filter(|(_, kind)| *kind != "enable");
    assert_eq!(recorded.count(), boards.len());
    for (pid, board) in boards {
        let mut h = Fake::new(board.block_len());
        let (mut m, caps) = start(pid, &mut h).unwrap();
        assert!(h.features.is_empty(), "{pid:04x}: start only reads");
        let count = caps.layout.leds.len();
        match board {
            Board::Bytes112 | Board::Bytes162(_) => {
                m.frame(&colors(count), &mut h).unwrap();
                assert_eq!(
                    h.features,
                    [upstream[&(pid, "static")].clone()],
                    "{pid:04x}"
                );
            }
            Board::Bytes185(b) if b.direct == Direct::PerLed => {
                m.frame(&colors(count), &mut h).unwrap();
                m.frame(&colors(count), &mut h).unwrap();
                let leds = upstream[&(pid, "leds")].clone();
                assert_eq!(leds.len(), PER_LED_LEN);
                assert_eq!(
                    h.features,
                    [upstream[&(pid, "enable")].clone(), leds.clone(), leds],
                    "{pid:04x}"
                );
            }
            Board::Bytes185(b) => {
                // Upstream counts a Corsair header here that this module leaves
                // alone, so give the LEDs behind it the same colours as upstream.
                let mut all = colors(count + 1);
                match b.zones.iter().position(|&z| z == 11) {
                    Some(at) => {
                        let before = b.zones[..at].iter().map(|&z| if z == 13 { 6 } else { 1 });
                        // Zones without LEDs are not counted.
                        let empty = b.zones[..at]
                            .iter()
                            .filter(|&&z| (z == 3 && b.pipe1 == 0) || (z == 4 && b.pipe2 == 0));
                        all.remove(before.sum::<usize>() - empty.count());
                    }
                    None => all.truncate(count),
                }
                m.frame(&all, &mut h).unwrap();
                let sent = &h.features[0];
                let mut want = upstream[&(pid, "zones")].clone();
                if pid == 0x7E28 {
                    // Upstream's Direct forgets brightness and custom colour for
                    // onboard LED 6 of this board; its Static mode sets both.
                    (want[68], want[72]) = (0x28, 0x80);
                }
                assert_eq!(sent.len(), want.len());
                for at in 0..185 {
                    if sent[at] != want[at] {
                        // Any other byte is the one the board reported.
                        assert_eq!(sent[at], h.settings[at], "{pid:04x} byte {at}");
                    }
                }
                // Each colour sits in the same record as in upstream's report.
                for c in &all {
                    let record = [1, c.r, c.g, c.b, 0x28, c.r, c.g, c.b, 0x80, 0];
                    let at = sent.windows(10).position(|w| w == record).unwrap();
                    assert_eq!(want[at..at + 10], record, "{pid:04x}");
                }
                assert_eq!(&sent[74..84], &want[74..84], "{pid:04x} onboard master");
                assert_eq!(&sent[53..64], &h.settings[53..64], "{pid:04x} Corsair");
                assert_eq!([sent[41], sent[52]], [h.settings[41], h.settings[52]]);
                assert_eq!(h.features.len(), 1);
            }
        }
        for p in h.features.iter().filter(|p| p[0] == 0x52) {
            assert_eq!(p.len(), board.block_len());
            assert_eq!(p.last(), Some(&0), "{pid:04x}: save flag");
        }
    }
}

/// Zone based boards: which bytes may differ from what the board reported.
#[test]
fn zone_colours_reach_exactly_their_records() {
    // MPG X570 GAMING PLUS: two RGB, two ARGB headers, six onboard LEDs
    let mut h = Fake::new(185);
    let (mut m, caps) = start(0x7C37, &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 10);
    m.frame(&colors(10), &mut h).unwrap();
    let p = &h.features[0];
    let c = colors(10);
    let record = |c: Rgb| [1, c.r, c.g, c.b, 0x28, c.r, c.g, c.b, 0x80, 0];
    let mut want = h.settings.clone();
    want[74..84].copy_from_slice(&record(Rgb::default()));
    for (at, led) in [
        (1, 0),
        (174, 1),
        (31, 2),
        (42, 3),
        (84, 4),
        (94, 5),
        (104, 6),
        (114, 7),
        (124, 8),
        (134, 9),
    ] {
        want[at..at + 10].copy_from_slice(&record(c[led]));
    }
    assert_eq!(p, &want);
}

#[test]
fn settings_block_is_sent_only_when_it_changes() {
    for (pid, board) in supported_boards() {
        if matches!(board, Board::Bytes185(b) if b.direct == Direct::PerLed) {
            continue;
        }
        let mut h = Fake::new(board.block_len());
        let (mut m, caps) = start(pid, &mut h).unwrap();
        let first = colors(caps.layout.leds.len());
        let mut second = first.clone();
        second[0].r ^= 0xFF;
        for _ in 0..3 {
            m.frame(&first, &mut h).unwrap();
        }
        assert_eq!(h.features.len(), 1, "{pid:04x}");
        m.frame(&second, &mut h).unwrap();
        m.frame(&second, &mut h).unwrap();
        assert_eq!(h.features.len(), 2, "{pid:04x}");
        // After a failure the board may show either picture, so send again.
        h.fail = true;
        assert!(m.frame(&first, &mut h).is_err());
        h.fail = false;
        m.frame(&second, &mut h).unwrap();
        assert_eq!(h.features.len(), 4, "{pid:04x}");
        assert_eq!(h.features[3], h.features[1], "{pid:04x}");
    }
}

#[test]
fn shutdown_puts_the_read_settings_back() {
    for (pid, board) in supported_boards() {
        let mut h = Fake::new(board.block_len());
        let (mut m, caps) = start(pid, &mut h).unwrap();
        assert_eq!(caps.restore, Restore::Firmware);
        m.frame(&colors(caps.layout.leds.len()), &mut h).unwrap();
        let sent = h.features.len();
        m.shutdown(None, &mut h).unwrap();
        let restored = h.features[sent..].to_vec();
        assert_eq!(restored.len(), if board.block_len() == 185 { 2 } else { 1 });
        assert!(restored.iter().all(|p| *p == h.settings), "{pid:04x}");
        // A second shutdown, or one without any frame, sends nothing.
        m.shutdown(None, &mut h).unwrap();
        assert_eq!(h.features.len(), sent + restored.len());
        let mut h = Fake::new(board.block_len());
        start(pid, &mut h)
            .unwrap()
            .0
            .shutdown(None, &mut h)
            .unwrap();
        assert!(h.features.is_empty());
    }
}

#[test]
fn wrong_layout_is_refused_before_anything_is_sent() {
    for (pid, board) in supported_boards() {
        for len in [0, 1, 64, 111, 114, 161, 164, 184, 187, 200, 112, 162, 185] {
            if len == board.block_len() {
                continue;
            }
            let mut h = Fake::new(200);
            h.settings.truncate(len);
            assert!(start(pid, &mut h).is_err(), "{pid:04x} with {len} bytes");
            assert!(h.features.is_empty() && h.writes.is_empty());
        }
        // Some backends count one byte more.
        let mut h = Fake::new(board.block_len());
        h.settings.push(0);
        let (mut m, caps) = start(pid, &mut h).unwrap();
        m.frame(&colors(caps.layout.leds.len()), &mut h).unwrap();
        m.shutdown(None, &mut h).unwrap();
        assert_eq!(h.features.last().unwrap().len(), board.block_len());
    }
}

#[test]
fn unexpected_settings_are_refused_before_anything_is_sent() {
    for (pid, len) in [(0x7B16, 112), (0x7B12, 162), (0x7C37, 185), (0x7C91, 185)] {
        // report ID, mode, brightness, save flag
        for (at, value) in [(0, 0x51), (1, 40), (1, 0xFF), (5, 11 << 2), (len - 1, 1)] {
            let mut h = Fake::new(len);
            h.settings[at] = value;
            assert!(start(pid, &mut h).is_err(), "{pid:04x} byte {at}");
            assert!(h.features.is_empty() && h.writes.is_empty());
        }
    }
}

#[test]
fn firmware_version_is_required_and_checked() {
    let mut h = Fake::new(185);
    let (_, caps) = start(0x7C56, &mut h).unwrap();
    assert_eq!(caps.firmware.as_deref(), Some("APROM: 2.5, LDROM: 2.5"));
    assert_eq!(h.writes.len(), 2);
    for (packet, command) in h.writes.iter().zip([0xB0, 0xB6]) {
        assert_eq!(packet.len(), 64);
        assert_eq!(packet[..2], [0x01, command]);
        assert!(packet[2..].iter().all(|b| *b == 0xCC));
    }
    // upstream: MPG B550 GAMING PLUS needs firmware 0.6
    for (answer, ok) in [
        (vec![1, 0, 6], true),
        (vec![1, 0, 5], false),
        (vec![], false),
    ] {
        let mut h = Fake::new(185);
        h.aprom = answer;
        assert_eq!(start(0x7C56, &mut h).is_ok(), ok);
        assert!(h.features.is_empty());
    }
}

#[test]
fn locked_boards_stay_locked() {
    assert_eq!(DETECTORS.len(), 111);
    let supported = DETECTORS.iter().filter(|d| locked(d).is_none()).count();
    assert_eq!(supported, 94);
    // Not in the table: rows OpenRGB compiles out because of the bricking risk.
    for pid in [0x3EA4, 0x7B10, 0x7C42, 0x7C85, 0x905D] {
        assert!(!crate::table::identify(&iface(pid)).supported);
    }
    // Direct switched off upstream, nothing sent upstream, unknown zones, 761 bytes
    for pid in [0x7C59, 0x7C76, 0x7C83, 0x7C86, 0x7D88, 0x7D04, 0x7E59] {
        let id = crate::table::identify(&iface(pid));
        assert!(!id.supported && id.reason.is_some(), "{pid:04x}");
        let mut h = Fake::new(185);
        let mut m = MsiMotherboard::default();
        assert!(m.initialize(&iface(pid), &mut h).is_err());
        assert!(h.features.is_empty() && h.writes.is_empty());
    }
    let mut x870 = common();
    (x870.usage_page, x870.usage) = (0xFF00, 0x01);
    assert!(!crate::table::identify(&x870).supported);
}

#[test]
fn common_id_needs_a_known_product_id_in_the_serial_number() {
    let mut m = MsiMotherboard::default();
    let mut h = Fake::new(185);
    assert!(m.initialize(&common(), &mut h).is_err());
    for serial in [
        None,
        Some(""),
        Some("7E1"),
        Some("+E12"),
        Some("7E59XX"),
        Some("ä7E12"),
    ] {
        assert!(!m.probe(&common(), &mut Serial(serial)).unwrap().supported);
        assert!(m.initialize(&common(), &mut h).is_err(), "{serial:?}");
    }
    assert!(h.features.is_empty() && h.writes.is_empty());
    let id = m.probe(&common(), &mut Serial(Some("7E12000001"))).unwrap();
    assert!(id.supported && id.reason.is_none());
    let caps = m.initialize(&common(), &mut h).unwrap();
    assert_eq!(caps.zones.len(), 4);
    // Other boards are not asked for their serial number.
    struct Never;
    impl ProbeHid for Never {
        fn serial_string(&mut self) -> Result<Option<String>, ModuleError> {
            panic!()
        }
        fn product_string(&mut self) -> Result<Option<String>, ModuleError> {
            panic!()
        }
        fn feature(&mut self, _: u8, _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!()
        }
    }
    assert!(m.probe(&iface(0x7C37), &mut Never).unwrap().supported);
}

#[test]
fn layouts_are_valid_and_wrong_frames_are_refused() {
    for (pid, board) in supported_boards() {
        let mut h = Fake::new(board.block_len());
        let (mut m, caps) = start(pid, &mut h).unwrap();
        caps.layout.validate().unwrap();
        let count = caps.layout.leds.len();
        assert!(count > 0);
        assert_eq!(caps.zones.iter().map(|z| z.leds).sum::<usize>(), count);
        assert!(m.frame(&colors(count + 1), &mut h).is_err());
        assert!(m.frame(&[], &mut h).is_err());
        assert!(h.features.is_empty());
        if let Board::Bytes185(b) = board {
            let used = b.onboard + b.pipe1 + b.pipe2 + b.jrgbs + 40 + 40 + 120;
            assert!(used <= 240, "{pid:04x}: colours fit the report");
        }
    }
    assert_eq!(ENABLE_PER_LED[184], 0);
}

#[test]
fn matches_usage_page_and_usage_on_any_interface() {
    // upstream: REGISTER_HID_DETECTOR_PU(..., 0x0001, 0x00)
    let mut i = iface(0x7C37);
    for interface in [-1, 0, 2] {
        i.interface = interface;
        assert!(crate::table::identify(&i).supported);
    }
    i.usage = 1;
    assert!(!crate::table::identify(&i).supported);
}
