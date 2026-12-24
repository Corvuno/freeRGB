// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use crate::zones::{Port, PORTS};
use crate::{table, Logitech};
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{Capabilities, DeviceKind, ErrorCode, InterfaceInfo, ModuleError};
use std::collections::VecDeque;

const NAME: u8 = 3;
const LEDS: u8 = 6;
const WIRELESS: u8 = 9;
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

/// A simulated device with feature 0x8070 at one HID++ index.
struct Fake {
    index: u8,
    present: bool,
    has_leds: bool,
    per_key: bool,
    unplugged: bool,
    busy: usize,
    /// Effect types per zone; the static one is not always first.
    effects: Vec<Vec<u16>>,
    control: [u8; 2],
    shown: Vec<Option<Rgb>>,
    inbox: VecDeque<Vec<u8>>,
    /// Every request the device took, as `[feature, function, data..]`.
    seen: Vec<Vec<u8>>,
}

impl Fake {
    fn new(index: u8) -> Self {
        Self {
            index,
            present: true,
            has_leds: true,
            per_key: false,
            unplugged: false,
            busy: 0,
            effects: vec![vec![0, 1, 3], vec![0, 3, 10, 1]],
            control: [0, 0],
            shown: vec![None; 2],
            inbox: VecDeque::new(),
            seen: Vec::new(),
        }
    }
    fn say(&mut self, feature: u8, function: u8, data: &[u8]) {
        let mut r = vec![0x11, self.index, feature, function];
        r.extend(data);
        r.resize(20, 0);
        self.inbox.push_back(r);
    }
    fn lighting_writes(&self) -> Vec<&Vec<u8>> {
        self.seen
            .iter()
            .filter(|r| r[0] == LEDS && r[1] >= 0x30)
            .collect()
    }
}

impl Hid for Fake {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        if self.unplugged {
            return Err(ModuleError::new(ErrorCode::Disconnected, "gone"));
        }
        assert_eq!((p.len(), p[0]), (20, 0x11), "only long reports");
        if !self.present || p[1] != self.index {
            return Ok(p.len());
        }
        let (feature, function, d) = (p[2], p[3], &p[4..]);
        let mut request = vec![feature, function & 0xF0];
        request.extend(d);
        self.seen.push(request);
        let mut answer = vec![0; 16];
        match (feature, function & 0xF0) {
            (0, 0) => {
                answer[0] = match u16::from_be_bytes([d[0], d[1]]) {
                    0x0005 => NAME,
                    0x1D4B => WIRELESS,
                    0x8070 if self.has_leds => LEDS,
                    0x8080 if self.per_key => 12,
                    _ => 0,
                }
            }
            (NAME, 0x00) => answer[0] = 20,
            (NAME, 0x10) => {
                let part = &b"G502 LIGHTSPEED MICE"[usize::from(d[0])..];
                let n = part.len().min(16);
                answer[..n].copy_from_slice(&part[..n]);
            }
            (LEDS, 0x00) => answer[0] = self.effects.len() as u8,
            (LEDS, 0x10) => {
                let location = [1, 2][usize::from(d[0])];
                let count = self.effects[usize::from(d[0])].len() as u8;
                answer[..4].copy_from_slice(&[d[0], 0, location, count]);
            }
            (LEDS, 0x20) => {
                let kind = self.effects[usize::from(d[0])][usize::from(d[1])];
                answer[..2].copy_from_slice(&d[..2]);
                answer[2..4].copy_from_slice(&kind.to_be_bytes());
            }
            (LEDS, 0x30) if self.busy > 0 => {
                self.busy -= 1;
                self.say(0xFF, feature, &[function, 0x08]);
                return Ok(p.len());
            }
            (LEDS, 0x30) => {
                let zone = usize::from(d[0]);
                assert_eq!(self.effects[zone][usize::from(d[1])], 1, "static effect");
                assert_eq!(&d[6..], &[0; 10], "nothing is stored");
                if self.control == [1, 1] {
                    self.shown[zone] = Some(Rgb {
                        r: d[2],
                        g: d[3],
                        b: d[4],
                    });
                }
            }
            (LEDS, 0x80) => self.control = [d[0], d[1]],
            other => panic!("unexpected request {other:?}"),
        }
        self.say(feature, function, &answer);
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.inbox.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

fn interface(p: &Port) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x046D,
        pid: p.pid,
        interface: p.interface.unwrap_or(1),
        usage_page: p.usage_page,
        usage: p.usage,
        product: None,
    }
}

fn pid(pid: u16) -> InterfaceInfo {
    interface(PORTS.iter().find(|p| p.pid == pid).unwrap())
}

fn started(pid_: u16, h: &mut Fake) -> (Logitech, Capabilities) {
    let mut m = Logitech::default();
    let c = m.initialize(&pid(pid_), h).unwrap();
    (m, c)
}

#[test]
fn every_port_is_in_the_inventory_and_only_its_own_interface_is_claimed() {
    for p in PORTS {
        assert!(DETECTORS.iter().any(|d| d.vid == 0x046D && d.pid == p.pid));
        let i = interface(p);
        let id = table::identify(&i);
        assert!(id.supported, "{:04x}", p.pid);
        assert_eq!(id.kind, Some(p.kind));
        let other = InterfaceInfo { usage: 1, ..i };
        assert!(!table::identify(&other).supported);
    }
}

#[test]
fn receivers_and_keyboards_of_other_drivers_stay_untouched() {
    for pid in [0xC547, 0xC095, 0xC33F, 0xC232] {
        let i = InterfaceInfo {
            vid: 0x046D,
            pid,
            interface: 2,
            usage_page: 0xFF00,
            usage: 2,
            product: None,
        };
        assert!(!table::identify(&i).supported, "{pid:04x}");
    }
}

#[test]
fn setup_reads_zones_without_writing_lighting() {
    let mut h = Fake::new(0xFF);
    let (_, c) = started(0xC08B, &mut h);
    assert_eq!(c.name, "Logitech G502 LIGHTSPEED MICE");
    assert_eq!(c.kind, DeviceKind::Mouse);
    let names: Vec<_> = c.layout.leds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Primary", "Logo"]);
    assert!(h.lighting_writes().is_empty());
}

#[test]
fn colours_use_each_zones_static_effect_and_are_not_stored() {
    let mut h = Fake::new(0xFF);
    let (mut m, _) = started(0x0AB5, &mut h);
    m.frame(&[RED, BLUE], &mut h).unwrap();
    assert_eq!(h.shown, [Some(RED), Some(BLUE)]);
    let w = h.lighting_writes();
    assert_eq!(w[0][..4], [LEDS, 0x80, 1, 1]);
    assert_eq!(w[1][..8], [LEDS, 0x30, 0, 1, 255, 0, 0, 2]);
    assert_eq!(w[2][..8], [LEDS, 0x30, 1, 3, 0, 0, 255, 2]);
    let before = h.seen.len();
    m.frame(&[RED, BLUE], &mut h).unwrap();
    assert_eq!(h.seen.len(), before, "unchanged colours cost nothing");
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.control, [0, 0]);
}

#[test]
fn a_mouse_behind_the_receiver_is_found_in_its_slot() {
    let mut h = Fake::new(3);
    let (mut m, _) = started(0xC539, &mut h);
    m.frame(&[RED, RED], &mut h).unwrap();
    assert_eq!(h.shown, [Some(RED), Some(RED)]);
}

#[test]
fn a_device_without_this_lighting_is_refused_without_lighting_commands() {
    for (has_leds, per_key) in [(false, false), (true, true)] {
        let mut h = Fake::new(1);
        (h.has_leds, h.per_key) = (has_leds, per_key);
        let e = Logitech::default()
            .initialize(&pid(0xC539), &mut h)
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        assert!(h.lighting_writes().is_empty());
    }
}

#[test]
fn a_silent_device_asks_to_be_switched_on() {
    let mut h = Fake::new(1);
    h.present = false;
    let e = Logitech::default()
        .initialize(&pid(0xC539), &mut h)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
}

#[test]
fn a_device_that_slept_gets_its_colours_back() {
    let mut h = Fake::new(1);
    let (mut m, _) = started(0xC539, &mut h);
    m.frame(&[RED, RED], &mut h).unwrap();
    h.present = false;
    m.frame(&[BLUE, BLUE], &mut h).unwrap();
    m.tick(&mut h).unwrap();
    (h.present, h.control, h.shown) = (true, [0, 0], vec![None; 2]);
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [Some(BLUE), Some(BLUE)]);
}

#[test]
fn a_reconnect_between_frames_is_noticed() {
    let mut h = Fake::new(1);
    let (mut m, _) = started(0xC539, &mut h);
    m.frame(&[RED, RED], &mut h).unwrap();
    (h.control, h.shown) = ([0, 0], vec![None; 2]);
    h.say(WIRELESS, 0x00, &[1, 1, 1]);
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [Some(RED), Some(RED)]);
}

#[test]
fn another_program_loses_the_lighting_at_the_next_tick() {
    let mut h = Fake::new(0xFF);
    let (mut m, _) = started(0xC08B, &mut h);
    m.frame(&[RED, RED], &mut h).unwrap();
    (h.control, h.shown) = ([0, 0], vec![None; 2]);
    h.say(LEDS, 0x8A, &[0, 0]);
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [Some(RED), Some(RED)]);
    let writes = h.lighting_writes().len();
    m.tick(&mut h).unwrap();
    assert_eq!(
        h.lighting_writes().len(),
        writes,
        "quiet when nothing changed"
    );
}

#[test]
fn busy_is_retried_and_unplugging_is_an_error() {
    let mut h = Fake::new(0xFF);
    let (mut m, _) = started(0xC08B, &mut h);
    h.busy = 1;
    m.frame(&[RED, RED], &mut h).unwrap();
    assert_eq!(h.shown, [Some(RED), Some(RED)]);
    h.unplugged = true;
    assert!(m.frame(&[BLUE, RED], &mut h).is_err());
}
