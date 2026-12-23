// SPDX-License-Identifier: GPL-2.0-or-later
//! Compares every HID call with a recording of the upstream C++ driver.
//! Simulated only: nothing here has seen a keyboard.
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{companion, ErrorCode, InterfaceInfo, ModuleError, Op};
use freergb_module_roccat_vulcan::devices::{self, Device, DEVICES};
use freergb_module_roccat_vulcan::{layout, RoccatVulcan, LED_PORT};

struct Recorder {
    log: Vec<String>,
    version: u8,
    layout: u8,
    ready: u8,
    info_len: usize,
    backlog: usize,
    waited: u64,
}

impl Recorder {
    fn new(version: u8, layout: u8) -> Self {
        Self {
            log: vec![],
            version,
            layout,
            ready: 1,
            info_len: usize::MAX,
            backlog: 0,
            waited: 0,
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Hid for Recorder {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        self.waited += ms;
        Ok(())
    }
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("no output reports on the control interface")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("no input reports on the control interface")
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.log.push(format!("F0 {}", hex(r)));
        Ok(r.len())
    }
    fn get_feature(&mut self, prefix: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        self.log.push(format!("G0 {:02x} {len}", prefix[0]));
        let mut b = vec![0; len];
        b[0] = prefix[0];
        if prefix[0] == 0x04 {
            b[1] = self.ready;
        } else {
            b[2] = self.version;
            b[6] = self.layout;
            b.truncate(self.info_len);
        }
        Ok(b)
    }
    fn companion_call(
        &mut self,
        port: u8,
        op: Op,
        data: &[u8],
        len: usize,
        timeout: i32,
    ) -> Result<(usize, Vec<u8>), ModuleError> {
        assert_eq!(port, LED_PORT);
        match op {
            Op::Write => self.log.push(format!("W1 {}", hex(data))),
            Op::Read => {
                self.log.push(format!("R1 {len} {timeout}"));
                if self.backlog > 0 {
                    self.backlog -= 1;
                    return Ok((65, vec![1; 65]));
                }
            }
            other => panic!("unexpected {other:?}"),
        }
        Ok((data.len(), vec![]))
    }
}

fn control(d: &Device) -> InterfaceInfo {
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: 1,
        usage_page: d.control_page,
        usage: 0,
        product: None,
    }
}

fn by_pid(pid: u16) -> &'static Device {
    DEVICES.iter().find(|d| d.pid == pid).unwrap()
}

#[test]
fn every_call_equals_the_upstream_driver() {
    let golden = include_str!("data/upstream.txt");
    let mut seen = std::collections::BTreeSet::new();
    for case in golden.split("\nD ").skip(1) {
        let (head, calls) = case.split_once('\n').unwrap();
        let mut h = head.split(' ');
        let pid = u16::from_str_radix(h.next().unwrap(), 16).unwrap();
        let version: u8 = h.next().unwrap().parse().unwrap();
        let reported: u8 = h.next().unwrap().parse().unwrap();
        seen.insert(pid);

        let mut hid = Recorder::new(version, reported);
        let mut module = RoccatVulcan::default();
        let caps = module.initialize(&control(by_pid(pid)), &mut hid).unwrap();
        let n = caps.layout.leds.len();
        // Upstream paints black at once, then the harness sets a pattern.
        module.frame(&vec![Rgb::default(); n], &mut hid).unwrap();
        let pattern: Vec<_> = (0..n)
            .map(|i| Rgb {
                r: (i * 7 + 1) as u8,
                g: (i * 13 + 2) as u8,
                b: (i * 29 + 3) as u8,
            })
            .collect();
        module.frame(&pattern, &mut hid).unwrap();
        let expected: Vec<_> = calls.lines().collect();
        assert_eq!(hid.log, expected, "{head}");
        let v = version;
        assert_eq!(
            caps.firmware.unwrap(),
            format!("{}.{:02}", v / 100, v % 100)
        );
    }
    assert_eq!(seen.len(), DEVICES.len());
}

#[test]
fn package_permission_matches_the_device_table() {
    let policy: companion::Policy =
        serde_json::from_str(include_str!("../companion-policy.json")).unwrap();
    policy.validate().unwrap();
    let expected: Vec<_> = DEVICES
        .iter()
        .map(|d| companion::Interface {
            port: LED_PORT,
            vid: d.vid,
            pid: d.pid,
            interface: d.led_interface,
            usage_page: d.led_page,
            usage: None,
        })
        .collect();
    assert_eq!(policy.interfaces, expected);
}

#[test]
fn only_the_control_interface_is_claimed() {
    for d in DEVICES {
        assert_eq!(devices::find(&control(d)), Some(d));
        let mut other = control(d);
        other.interface = d.led_interface;
        assert!(devices::find(&other).is_none());
        other = control(d);
        other.usage_page = 0x000C;
        assert!(devices::find(&other).is_none());
    }
    let mut typing = control(by_pid(0x5001));
    typing.usage = 6;
    assert!(devices::find(&typing).is_none());
}

#[test]
fn layouts_without_an_upstream_table_fall_back() {
    let keys = |pid, reported| layout(by_pid(pid), reported).unwrap().keys.len();
    assert_eq!(keys(0x3098, Some(0)), 104);
    for iso in 1..=3 {
        assert_eq!(keys(0x3098, Some(iso)), 105);
    }
    assert_eq!(keys(0x3098, Some(6)), 104); // no JIS table: US
    assert_eq!(keys(0x3098, None), 104);
    assert_eq!(keys(0x2EE2, Some(6)), 151);
    assert_eq!(keys(0x2EE2, Some(2)), 147); // no ISO table: US
    assert_eq!(keys(0x2F4E, Some(0)), 108); // only an ISO table exists
    assert_eq!(keys(0x3124, Some(6)), 5);
}

#[test]
fn a_short_information_report_means_us() {
    let mut hid = Recorder::new(103, 2);
    hid.info_len = 6;
    let caps = RoccatVulcan::default()
        .initialize(&control(by_pid(0x3098)), &mut hid)
        .unwrap();
    assert_eq!(caps.layout.leds.len(), 104);
}

#[test]
fn a_keyboard_that_is_never_ready_is_refused_within_the_delay_limit() {
    let mut hid = Recorder::new(103, 0);
    hid.ready = 0;
    let mut module = RoccatVulcan::default();
    let error = module
        .initialize(&control(by_pid(0x3098)), &mut hid)
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Timeout);
    // Direct mode is not switched on, and two waits stay below one second.
    assert_eq!(hid.log.iter().filter(|l| l.starts_with('F')).count(), 1);
    assert!(hid.waited * 2 <= 1000);
    assert!(module.frame(&[], &mut hid).is_err());
}

#[test]
fn a_flood_of_answers_cannot_block_a_frame() {
    let mut hid = Recorder::new(103, 0);
    let mut module = RoccatVulcan::default();
    module
        .initialize(&control(by_pid(0x3124)), &mut hid)
        .unwrap();
    hid.backlog = usize::MAX;
    module.frame(&[Rgb::default(); 5], &mut hid).unwrap();
    assert!(hid.log.len() < 64);
}

#[test]
fn shutdown_paints_the_final_colour_and_sends_no_mode_change() {
    let mut hid = Recorder::new(103, 0);
    let mut module = RoccatVulcan::default();
    module
        .initialize(&control(by_pid(0x3124)), &mut hid)
        .unwrap();
    hid.log.clear();
    module
        .shutdown(Some(Rgb { r: 9, g: 8, b: 7 }), &mut hid)
        .unwrap();
    assert!(hid.log[0].starts_with("W1 00a1014009"));
    assert!(!hid.log.iter().any(|l| l.starts_with('F')));
}
