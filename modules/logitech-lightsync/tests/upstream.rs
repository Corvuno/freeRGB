// SPDX-License-Identifier: GPL-2.0-or-later
//! Compares every HID call with a recording of the upstream C++ driver.
//! Simulated only: nothing here has seen a mouse.
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{companion, ErrorCode, InterfaceInfo, ModuleError, Op};
use freergb_module_logitech_lightsync::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Mouse {
    log: Vec<String>,
    answers: VecDeque<Vec<u8>>,
    /// Given instead of the normal answer.
    instead: Option<Vec<Vec<u8>>>,
    /// Unrelated reports before each answer.
    noise: usize,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Mouse {
    fn request(&mut self, port: u8, r: &[u8]) {
        self.log.push(format!("W{port} {}", hex(r)));
        self.answers
            .extend((0..self.noise).map(|_| vec![0x02, 0, 0, 0, 0]));
        match &self.instead {
            Some(reports) => self.answers.extend(reports.clone()),
            None => {
                let mut answer = vec![0; 20];
                answer[..4].copy_from_slice(&[0x11, r[1], r[2], r[3]]);
                self.answers.push_back(answer);
            }
        }
    }
}

impl Hid for Mouse {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.request(0, r);
        Ok(r.len())
    }
    fn read(&mut self, len: usize, timeout: i32) -> Result<Vec<u8>, ModuleError> {
        assert!(timeout > 0);
        self.log.push(format!("R0 {len}"));
        Ok(self.answers.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("no feature reports")
    }
    fn companion_call(
        &mut self,
        port: u8,
        op: Op,
        data: &[u8],
        _: usize,
        _: i32,
    ) -> Result<(usize, Vec<u8>), ModuleError> {
        assert_eq!((port, op), (COMMAND_PORT, Op::Write));
        self.request(1, data);
        Ok((data.len(), vec![]))
    }
}

fn interface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface: INTERFACE,
        usage_page: PAGE,
        usage: MAIN_USAGE,
        product: None,
    }
}

#[test]
fn every_call_equals_the_upstream_driver() {
    let golden = include_str!("data/upstream.txt");
    let mut seen = 0;
    for case in golden.split("\nD ").skip(1) {
        let (pids, rest) = case.split_once('\n').unwrap();
        for pid in pids.split(' ') {
            seen += 1;
            let mut hid = Mouse::default();
            let mut module = Lightsync::default();
            let pid = u16::from_str_radix(pid, 16).unwrap();
            let caps = module.initialize(&interface(pid), &mut hid).unwrap();
            let n = caps.layout.leds.len();
            module.frame(&vec![Rgb::default(); n], &mut hid).unwrap();
            let colors: Vec<_> = (0..n as u8)
                .map(|i| Rgb {
                    r: 0x11 + i * 0x44,
                    g: 0x22 + i * 0x44,
                    b: 0x33 + i * 0x44,
                })
                .collect();
            module.frame(&colors, &mut hid).unwrap();
            let mut all: Vec<_> = caps
                .layout
                .leds
                .iter()
                .map(|l| format!("L {}", l.name))
                .collect();
            all.append(&mut hid.log);
            assert_eq!(all, rest.lines().collect::<Vec<_>>(), "{pid:04x}");
        }
    }
    assert_eq!(seen, DEVICES.len());
}

#[test]
fn no_colour_is_sent_unless_saving_to_flash_is_confirmed_off() {
    let hidpp1 = vec![0x10, 0xFF, 0x8F, 0x0E, 0x8A, 0x01, 0x00];
    let mut hidpp2 = vec![0; 20];
    hidpp2[..6].copy_from_slice(&[0x11, 0xFF, 0xFF, 0x0E, 0x8A, 0x07]);
    // An answer to some other command does not count either.
    let mut other = vec![0; 20];
    other[..4].copy_from_slice(&[0x11, 0xFF, 0x0E, 0x3A]);
    for (reports, code) in [
        (vec![hidpp1], ErrorCode::Unsupported),
        (vec![hidpp2], ErrorCode::Unsupported),
        (vec![other], ErrorCode::Timeout),
        (vec![], ErrorCode::Timeout),
    ] {
        let mut hid = Mouse {
            instead: Some(reports),
            ..Default::default()
        };
        let mut module = Lightsync::default();
        let error = module.initialize(&interface(0xC084), &mut hid).unwrap_err();
        assert_eq!(error.code, code);
        assert!(module.frame(&[Rgb::default()], &mut hid).is_err());
        module.shutdown(Some(Rgb::default()), &mut hid).unwrap();
        assert!(!hid.log.iter().any(|l| l.starts_with("W0")));
    }
}

#[test]
fn unrelated_reports_are_skipped_but_not_forever() {
    let mut hid = Mouse {
        noise: 3,
        ..Default::default()
    };
    let mut module = Lightsync::default();
    module.initialize(&interface(0xC085), &mut hid).unwrap();
    module.frame(&[Rgb::default()], &mut hid).unwrap();
    hid.noise = 1000;
    assert!(module.frame(&[Rgb::default()], &mut hid).is_err());
}

#[test]
fn shutdown_paints_but_never_leaves_direct_mode() {
    let mut hid = Mouse::default();
    let mut module = Lightsync::default();
    module.initialize(&interface(0xC080), &mut hid).unwrap();
    hid.log.clear();
    module
        .shutdown(Some(Rgb { r: 1, g: 2, b: 3 }), &mut hid)
        .unwrap();
    assert_eq!(hid.log.iter().filter(|l| l.starts_with("W0")).count(), 2);
    assert!(!hid.log.iter().any(|l| l.starts_with("W1")));
}

#[test]
fn only_the_colour_collection_is_claimed_and_the_policy_matches() {
    let policy: companion::Policy =
        serde_json::from_str(include_str!("../companion-policy.json")).unwrap();
    policy.validate().unwrap();
    assert_eq!(policy.interfaces.len(), DEVICES.len());
    for (d, rule) in DEVICES.iter().zip(&policy.interfaces) {
        assert_eq!(find(&interface(d.pid)), Some(d));
        let mut command = interface(d.pid);
        command.usage = COMMAND_USAGE;
        assert!(find(&command).is_none());
        let expected = companion::Interface {
            port: COMMAND_PORT,
            vid: VID,
            pid: d.pid,
            interface: INTERFACE,
            usage_page: PAGE,
            usage: Some(COMMAND_USAGE),
        };
        assert_eq!(*rule, expected);
    }
}
