// SPDX-License-Identifier: GPL-2.0-or-later
//! The module against a simulated mouse, compared with what OpenRGB's own code
//! sends to the same mouse (`data/upstream.txt`).
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{DeviceKind, ErrorCode, InterfaceInfo, ModuleError};
use freergb_module_logitech_hidpp_mouse::{find, LogitechMouse, DEVICES, MAIN_USAGE, PAGE, VID};
use std::collections::VecDeque;

const RECORDED: &str = include_str!("data/upstream.txt");

/// Feature 0x8070 at index 7; zones Primary and Logo; effects off, fixed, cycle.
#[derive(Default)]
struct Mouse {
    sent: Vec<String>,
    answers: VecDeque<Vec<u8>>,
    no_feature: bool,
    no_fixed: bool,
    refuses: Option<u8>,
    silent: bool,
    noisy: bool,
}

impl Hid for Mouse {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        assert_eq!(b.len(), 20);
        self.sent
            .push(b.iter().map(|v| format!("{v:02x}")).collect());
        if self.silent {
            return Ok(b.len());
        }
        let mut r = vec![0; 20];
        r[..4].copy_from_slice(&b[..4]);
        if self.noisy {
            // A button event from another feature must be skipped.
            self.answers.push_back(vec![0x11, 0xFF, 0x04, 0x00, 1]);
        }
        if self.refuses == Some(b[3]) {
            r[2] = 0xFF;
            r[3] = b[2];
            r[4] = b[3];
            r[5] = 2;
        } else if b[2] == 0 {
            r[4] = if self.no_feature { 0 } else { 7 };
        } else {
            match b[3] {
                0x00 => r[4] = 2,
                0x10 => (r[4], r[6], r[7]) = (b[4], b[4] + 1, 3),
                0x20 => {
                    r[4] = b[4];
                    r[5] = b[5];
                    r[7] = [0, if self.no_fixed { 10 } else { 1 }, 3][usize::from(b[5])];
                }
                _ => {}
            }
        }
        self.answers.push_back(r);
        Ok(b.len())
    }
    fn read(&mut self, _: usize, timeout_ms: i32) -> Result<Vec<u8>, ModuleError> {
        assert!(timeout_ms > 0);
        Ok(self.answers.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reports")
    }
}

fn iface(pid: u16, interface: i32) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface,
        usage_page: PAGE,
        usage: MAIN_USAGE,
        product: None,
    }
}

const COLORS: [Rgb; 2] = [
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

/// Upstream also asks for the name (feature 0x0005, index 3 here); the module
/// has the names in its table.
fn upstream() -> Vec<&'static str> {
    RECORDED
        .lines()
        .filter_map(|l| l.strip_prefix("W "))
        .filter(|w| !w.starts_with("11ff00010005") && !w.starts_with("11ff03"))
        .collect()
}

#[test]
fn every_device_sends_the_upstream_bytes() {
    for d in DEVICES {
        let mut m = LogitechMouse::default();
        let mut mouse = Mouse {
            noisy: true,
            ..Mouse::default()
        };
        let c = m
            .initialize(&iface(d.pid, d.interface.unwrap_or(1)), &mut mouse)
            .unwrap();
        assert_eq!(c.kind, d.kind);
        assert_eq!(c.layout.leds[0].name, "Primary");
        assert_eq!(c.layout.leds[1].name, "Logo");
        m.frame(&COLORS, &mut mouse).unwrap();
        assert_eq!(mouse.sent, upstream(), "{}", d.name);
    }
}

#[test]
fn nothing_is_stored_in_the_mouse() {
    let colour_writes: Vec<_> = upstream()
        .into_iter()
        .filter(|w| w.starts_with("11ff0730"))
        .collect();
    assert_eq!(colour_writes.len(), 2);
    // Byte 16 is the persistence of setZoneEffect: 0 is RAM only.
    assert!(colour_writes.iter().all(|w| &w[32..34] == "00"));
}

#[test]
fn a_mouse_that_cannot_be_driven_gets_no_write_command() {
    for mouse in [
        Mouse {
            no_feature: true,
            ..Mouse::default()
        },
        Mouse {
            no_fixed: true,
            ..Mouse::default()
        },
        Mouse {
            silent: true,
            ..Mouse::default()
        },
    ] {
        let mut mouse = mouse;
        let mut m = LogitechMouse::default();
        assert!(m.initialize(&iface(0xC08B, 1), &mut mouse).is_err());
        assert!(mouse
            .sent
            .iter()
            .all(|w| !w.starts_with("11ff0780") && !w.starts_with("11ff0730")));
        assert!(m.frame(&COLORS, &mut mouse).is_err());
    }
}

#[test]
fn errors_and_silence_fail() {
    let mut refused = Mouse {
        refuses: Some(0x80),
        ..Mouse::default()
    };
    let e = LogitechMouse::default()
        .initialize(&iface(0x407F, 2), &mut refused)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);

    let mut m = LogitechMouse::default();
    let mut mouse = Mouse::default();
    m.initialize(&iface(0x407F, 2), &mut mouse).unwrap();
    mouse.silent = true;
    assert_eq!(
        m.frame(&COLORS, &mut mouse).unwrap_err().code,
        ErrorCode::Timeout
    );
}

#[test]
fn shutdown_paints_only_a_requested_colour() {
    for (colour, writes) in [(None, 0), (Some(COLORS[0]), 2)] {
        let mut m = LogitechMouse::default();
        let mut mouse = Mouse::default();
        m.initialize(&iface(0xC083, 1), &mut mouse).unwrap();
        let before = mouse.sent.len();
        m.shutdown(colour, &mut mouse).unwrap();
        assert_eq!(mouse.sent.len(), before + writes);
    }
}

#[test]
fn other_interfaces_are_left_alone() {
    assert!(find(&iface(0xC08B, 1)).is_some());
    assert!(find(&iface(0xC08B, 0)).is_none());
    assert!(find(&iface(0xC08D, 0)).is_some());
    assert!(find(&iface(0xC539, 2)).is_none());
    let mut short = iface(0xC08B, 1);
    short.usage = 1;
    assert!(find(&short).is_none());
    assert_eq!(find(&iface(0x405F, 2)).unwrap().kind, DeviceKind::Mousemat);
}
