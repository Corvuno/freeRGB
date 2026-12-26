// SPDX-License-Identifier: GPL-2.0-or-later
//! The module against a simulated receiver, compared with what OpenRGB's own
//! code sends (`data/upstream.txt`).
use freergb_core::Rgb;
use freergb_module_api::companion::Policy;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{DeviceKind, ErrorCode, InterfaceInfo, ModuleError, Op};
use freergb_module_logitech_lightspeed_receiver::*;
use std::collections::VecDeque;

const RECORDED: &str = include_str!("data/upstream.txt");

/// Paired devices as (slot, wireless ID, switched on).
struct Fake {
    paired: Vec<(u8, u16, bool)>,
    sent: Vec<String>,
    short: VecDeque<Vec<u8>>,
    long: VecDeque<Vec<u8>>,
}

fn fake(paired: &[(u8, u16, bool)]) -> Fake {
    Fake {
        paired: paired.to_vec(),
        sent: vec![],
        short: VecDeque::new(),
        long: VecDeque::new(),
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}

impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        assert_eq!((b.len(), b[0], b[1]), (7, 0x10, 0xFF));
        self.sent.push(format!("W0 {}", hex(b)));
        let mut r = vec![0x10, 0xFF, b[2], b[3], 0, 0, 0];
        if b[2..4] == [0x81, 0x02] {
            r[5] = self.paired.len() as u8;
        }
        self.short.push_back(r);
        if b[2..4] == [0x80, 0x02] {
            for &(slot, id, on) in &self.paired {
                let [low, high] = id.to_le_bytes();
                let link = if on { 0x02 } else { 0x42 };
                self.short
                    .push_back(vec![0x10, slot, 0x41, 4, link, low, high]);
            }
        }
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.short.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reports")
    }
    /// Every device: feature 0x8070 at index 7, two zones, effects off, fixed, cycle.
    fn companion_call(
        &mut self,
        port: u8,
        op: Op,
        b: &[u8],
        _: usize,
        _: i32,
    ) -> Result<(usize, Vec<u8>), ModuleError> {
        assert_eq!(port, LONG_PORT);
        if op == Op::Read {
            return Ok((0, self.long.pop_front().unwrap_or_default()));
        }
        assert_eq!(op, Op::Write);
        self.sent.push(format!("W1 {}", hex(b)));
        let mut r = vec![0; 20];
        r[..4].copy_from_slice(&b[..4]);
        if b[2] == 0 {
            r[4] = 7;
        } else {
            match b[3] {
                0x00 => r[4] = 2,
                0x10 => (r[4], r[6], r[7]) = (b[4], b[4] + 1, 3),
                0x20 => (r[4], r[5], r[7]) = (b[4], b[5], [0, 1, 3][usize::from(b[5])]),
                _ => {}
            }
        }
        self.long.push_back(r);
        Ok((b.len(), vec![]))
    }
}

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface: INTERFACE,
        usage_page: PAGE,
        usage: 1,
        product: None,
    }
}

const RED: Rgb = Rgb { r: 9, g: 0, b: 0 };

/// Upstream also asks the mouse for its name and connection state.
fn upstream() -> Vec<String> {
    RECORDED
        .lines()
        .filter(|l| l.starts_with('W'))
        .filter(|l| {
            !l.starts_with("W0 1001")
                && !l.starts_with("W1 1101000100050")
                && !l.starts_with("W1 110103")
        })
        .map(|l| {
            l.replace("10ff81c5", "10ff8100")
                .replace("10ff80c5", "10ff8000")
        })
        .collect()
}

#[test]
fn sends_the_upstream_bytes() {
    for (_, pid) in RECEIVERS {
        let mut hid = fake(&[(1, 0x407F, true)]);
        let mut m = Receiver::default();
        let c = m.initialize(&iface(*pid), &mut hid).unwrap();
        assert_eq!(c.name, "Logitech G502 Wireless");
        let colors = [
            Rgb {
                r: 0x11,
                g: 0x22,
                b: 0x33,
            },
            Rgb {
                r: 0x44,
                g: 0x55,
                b: 0x66,
            },
        ];
        m.frame(&colors, &mut hid).unwrap();
        assert_eq!(hid.sent, upstream());
    }
}

#[test]
fn powerplay_drives_mat_and_mouse() {
    let mut hid = fake(&[(7, 0x405F, true), (1, 0x4079, true)]);
    let mut m = Receiver::default();
    let c = m.initialize(&iface(0xC53A), &mut hid).unwrap();
    assert_eq!(c.kind, DeviceKind::Mouse);
    let names: Vec<_> = c.layout.leds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Mat Primary", "Mat Logo", "Primary", "Logo"]);
    let before = hid.sent.len();
    m.shutdown(Some(RED), &mut hid).unwrap();
    let slots: Vec<_> = hid.sent[before..].iter().map(|w| &w[5..7]).collect();
    assert_eq!(slots, ["07", "07", "01", "01"]);
}

#[test]
fn a_switched_off_or_unknown_device_is_not_written() {
    for paired in [vec![(1, 0x407F, false)], vec![(1, 0x1234, true)], vec![]] {
        let mut hid = fake(&paired);
        let e = Receiver::default()
            .initialize(&iface(0xC539), &mut hid)
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        assert!(hid.sent.iter().all(|w| w.starts_with("W0")));
    }
}

#[test]
fn only_the_short_interface_of_a_receiver_is_taken() {
    let m = Receiver::default();
    assert!(m.identify(&iface(0xC539)).supported);
    assert!(!m.identify(&iface(0xC547)).supported);
    let mut long = iface(0xC539);
    long.usage = 2;
    assert!(!m.identify(&long).supported);
}

#[test]
fn companion_policy_matches_the_receivers() {
    let policy: Policy = serde_json::from_str(include_str!("../companion-policy.json")).unwrap();
    assert_eq!(policy.interfaces.len(), RECEIVERS.len());
    for (rule, (_, pid)) in policy.interfaces.iter().zip(RECEIVERS) {
        assert_eq!((rule.port, rule.vid, rule.pid), (LONG_PORT, VID, *pid));
        assert_eq!((rule.interface, rule.usage_page), (INTERFACE, PAGE));
        assert_eq!(rule.usage, Some(2));
    }
}
