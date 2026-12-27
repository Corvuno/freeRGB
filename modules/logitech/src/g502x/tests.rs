// SPDX-License-Identifier: GPL-2.0-or-later
use super::table::DETECTORS;
use super::{table, G502x, LEDS};
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{ErrorCode, InterfaceInfo, ModuleError, Restore};
use std::collections::VecDeque;

const NAME: u8 = 2;
const WIRELESS: u8 = 4;
const RGB_EFFECTS: u8 = 9;
const PER_LED: u8 = 10;
const PROFILES: u8 = 12;
/// Not 1..=8, so a mix-up of LED order and LED number shows.
const ZONES: [u8; 8] = [1, 2, 3, 5, 8, 9, 14, 17];

/// A simulated mouse behind a receiver slot (or on the cable).
struct Fake {
    index: u8,
    name: &'static str,
    lighting: bool,
    present: bool,
    busy_commits: usize,
    unplugged: bool,
    inbox: VecDeque<Vec<u8>>,
    /// Every request the mouse took, as `[feature, function, data..]`.
    seen: Vec<Vec<u8>>,
    staged: [Rgb; 8],
    shown: [Rgb; 8],
    calls: usize,
    waited: u64,
    /// Lighting control as the mouse holds it: mode and flags.
    control: [u8; 2],
    readable: bool,
}

impl Fake {
    fn new(index: u8) -> Self {
        Self {
            index,
            name: "G502 X PLUS",
            lighting: true,
            present: true,
            busy_commits: 0,
            unplugged: false,
            inbox: VecDeque::new(),
            seen: Vec::new(),
            staged: [Rgb::default(); 8],
            shown: [Rgb::default(); 8],
            calls: 0,
            waited: 0,
            control: [0, 0],
            readable: true,
        }
    }
    fn event(&mut self, feature: u8, function: u8, data: &[u8]) {
        let mut r = vec![0x11, self.index, feature, function];
        r.extend(data);
        r.resize(20, 0);
        self.inbox.push_back(r);
    }
    fn answer(&mut self, feature: u8, function: u8, d: &[u8]) -> Result<Vec<u8>, u8> {
        Ok(match (feature, function) {
            (0, 0x00) => {
                let index = match u16::from_be_bytes([d[0], d[1]]) {
                    0x0005 => NAME,
                    0x1D4B => WIRELESS,
                    0x8071 if self.lighting => RGB_EFFECTS,
                    0x8081 if self.lighting => PER_LED,
                    0x8100 => PROFILES,
                    _ => 0,
                };
                vec![index]
            }
            (NAME, 0x00) => vec![self.name.len() as u8],
            (NAME, 0x10) => self.name.bytes().skip(d[0].into()).take(16).collect(),
            (PER_LED, 0x00) => {
                let mut r = vec![0; 16];
                // Zone 0 is announced too, and is not an LED.
                for z in ZONES.into_iter().chain([0]) {
                    r[2 + usize::from(z / 8)] |= 1 << (z % 8);
                }
                r
            }
            (PER_LED, 0x10) => {
                for four in d.chunks(4).filter(|c| c[0] != 0) {
                    let n = ZONES.iter().position(|z| *z == four[0]).unwrap();
                    self.staged[n] = Rgb {
                        r: four[1],
                        g: four[2],
                        b: four[3],
                    };
                }
                vec![]
            }
            (PER_LED, 0x70) if self.busy_commits > 0 => {
                self.busy_commits -= 1;
                return Err(0x08);
            }
            (PER_LED, 0x70) => {
                self.shown = self.staged;
                vec![]
            }
            (RGB_EFFECTS, 0x00) if d[..2] == [0, 0xFF] => vec![0, 0, 0, 0, 6],
            (RGB_EFFECTS, 0x00) => {
                vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x20, 0x64]
            }
            // Idle after 60 s, dark after 63 s.
            (RGB_EFFECTS, 0x70) => vec![0, 0, 0, 0, 60, 0, 63],
            (RGB_EFFECTS, 0x10) => {
                assert_eq!(d[12], 0, "effects are never stored in the mouse");
                vec![]
            }
            (RGB_EFFECTS, 0x50) if d[0] == 0 && !self.readable => return Err(0x07),
            (RGB_EFFECTS, 0x50) => {
                if d[0] == 1 {
                    self.control = [d[1], d[2]];
                }
                vec![d[0], self.control[0], self.control[1]]
            }
            (RGB_EFFECTS, 0x80) => vec![],
            (PROFILES, _) => panic!("DPI and buttons belong to the mouse or G HUB"),
            _ => return Err(0x07),
        })
    }
    /// `SetSWControl` requests, without the ones that only read.
    fn takeovers(&self) -> usize {
        let set = |d: &&[u8]| d[0] == 1;
        self.took(RGB_EFFECTS, 0x50).into_iter().filter(set).count()
    }
    fn took(&self, feature: u8, function: u8) -> Vec<&[u8]> {
        self.seen
            .iter()
            .filter(|s| s[..2] == [feature, function])
            .map(|s| &s[2..])
            .collect()
    }
}

impl Hid for Fake {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        self.calls += 1;
        self.waited += ms;
        Ok(())
    }
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.calls += 1;
        if self.unplugged {
            return Err(ModuleError::new(ErrorCode::Disconnected, "simulated"));
        }
        if r[2..4] == [3, 0x1E] {
            // The G915 name question of the parent module; not this mouse's index.
            self.inbox
                .push_back(vec![0x11, r[1], 0xFF, 3, 0x1E, 0x07, 0]);
            return Ok(r.len());
        }
        assert_eq!((r.len(), r[0], r[3] & 0x0F), (20, 0x11, 0x07));
        if r[1] != self.index || !self.present {
            return Ok(r.len());
        }
        let (feature, function) = (r[2], r[3] & 0xF0);
        let mut seen = vec![feature, function];
        seen.extend(&r[4..]);
        self.seen.push(seen);
        match self.answer(feature, function, &r[4..]) {
            Ok(data) => self.event(feature, r[3], &data),
            Err(code) => self.event(0xFF, feature, &[r[3], code]),
        }
        Ok(r.len())
    }
    fn read(&mut self, _: usize, timeout_ms: i32) -> Result<Vec<u8>, ModuleError> {
        self.calls += 1;
        let report = self.inbox.pop_front();
        if report.is_none() {
            self.waited += timeout_ms as u64;
        }
        Ok(report.unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("the module sends no feature reports")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("the module reads no feature reports")
    }
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface.unwrap_or(1),
        usage_page: d.usage_page,
        usage: d.usage,
        product: None,
    }
}

fn ready() -> (G502x, Fake) {
    let (mut m, mut h) = (G502x::default(), Fake::new(2));
    m.initialize(&info_for(0), &mut h).unwrap();
    h.seen.clear();
    (m, h)
}

/// The daemon stops a module that needs more calls or time than this.
fn within_limits(h: &mut Fake, ms: u64) {
    assert!(h.calls <= 512, "{} calls", h.calls);
    assert!(h.waited < ms, "{} ms", h.waited);
    (h.calls, h.waited) = (0, 0);
}

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

#[test]
fn only_the_long_report_collections_match() {
    assert!(table::identify(&info_for(0)).supported);
    assert!(table::identify(&info_for(1)).supported);
    for change in [
        |i: &mut InterfaceInfo| i.interface = 1,
        |i: &mut InterfaceInfo| i.usage = 1,
        |i: &mut InterfaceInfo| i.usage_page = 1,
        |i: &mut InterfaceInfo| i.pid = 0xC548,
    ] {
        let mut i = info_for(0);
        change(&mut i);
        assert!(!table::identify(&i).supported);
    }
}

#[test]
fn setup_finds_the_mouse_and_changes_nothing_on_it() {
    for (row, index) in [(0, 1), (0, 6), (1, 0xFF)] {
        let (mut m, mut h) = (G502x::default(), Fake::new(index));
        let caps = m.initialize(&info_for(row), &mut h).unwrap();
        within_limits(&mut h, 10_000);
        assert_eq!(caps.name, "Logitech G502 X PLUS");
        assert_eq!(caps.layout.leds.len(), 8);
        assert_eq!(caps.restore, Restore::Firmware);
        let writes = [
            (RGB_EFFECTS, 0x10),
            (RGB_EFFECTS, 0x50),
            (RGB_EFFECTS, 0x80),
        ];
        for (feature, function) in writes.into_iter().chain([(PER_LED, 0x10)]) {
            assert!(h.took(feature, function).is_empty());
        }
        m.shutdown(None, &mut h).unwrap();
        assert!(h.took(RGB_EFFECTS, 0x50).is_empty(), "nothing to give back");
    }
}

#[test]
fn other_products_and_silent_mice_are_refused() {
    for (name, lighting, present, code) in [
        ("G PRO X SUPERLIGHT 2", true, true, ErrorCode::Unsupported),
        ("G502 X LIGHTSPEED", false, true, ErrorCode::Unsupported),
        ("G502 X PLUS", true, false, ErrorCode::Timeout),
    ] {
        let mut h = Fake::new(1);
        (h.name, h.lighting, h.present) = (name, lighting, present);
        let error = G502x::default()
            .initialize(&info_for(0), &mut h)
            .unwrap_err();
        assert_eq!(error.code, code, "{name}");
        within_limits(&mut h, 10_000);
        assert!(h.took(PER_LED, 0x10).is_empty());
    }
}

#[test]
fn first_frame_takes_over_in_the_recorded_order() {
    let (mut m, mut h) = ready();
    h.busy_commits = 2;
    m.frame(&[RED; 8], &mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
    let steps: Vec<(u8, u8, &[u8])> = h.seen.iter().map(|s| (s[0], s[1], &s[2..])).collect();
    let expect: [(u8, u8, &[u8]); 11] = [
        (RGB_EFFECTS, 0x50, &[1, 3, 6]),
        (RGB_EFFECTS, 0x80, &[1, 1]),
        (RGB_EFFECTS, 0x10, &[0xFF, 2, 0, 0, 0, 0, 0, 0, 0x20, 0x64]),
        (RGB_EFFECTS, 0x10, &[0xFF, 6]),
        (
            PER_LED,
            0x10,
            &[1, 255, 0, 0, 2, 255, 0, 0, 3, 255, 0, 0, 5, 255, 0, 0],
        ),
        (
            PER_LED,
            0x10,
            &[8, 255, 0, 0, 9, 255, 0, 0, 14, 255, 0, 0, 17, 255, 0, 0],
        ),
        (PER_LED, 0x70, &[]),
        (PER_LED, 0x70, &[]),
        (PER_LED, 0x70, &[]),
        (RGB_EFFECTS, 0x50, &[1, 3, 5]),
        (RGB_EFFECTS, 0x50, &[0, 0, 0]),
    ];
    assert_eq!(steps.len(), expect.len());
    for (step, want) in steps.iter().zip(expect) {
        let mut data = want.2.to_vec();
        data.resize(16, 0);
        assert_eq!((step.0, step.1, step.2), (want.0, want.1, &data[..]));
    }
}

#[test]
fn later_frames_send_only_what_changed() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    m.frame(&[RED; 8], &mut h).unwrap();
    assert!(h.seen.is_empty());
    let mut colors = [RED; 8];
    colors[6] = BLUE;
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(
        h.took(PER_LED, 0x10),
        [[14, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]
    );
    assert_eq!((h.seen.len(), h.shown), (2, colors));
    assert!(m.frame(&[RED; 7], &mut h).is_err());
}

#[test]
fn a_mouse_that_vanishes_is_taken_over_again_when_it_returns() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.present = false;
    m.frame(&[BLUE; 8], &mut h).unwrap();
    within_limits(&mut h, 2_000);
    m.frame(&[BLUE; 8], &mut h).unwrap();
    assert_eq!(h.waited, 0, "frames do not wait for an absent mouse");
    m.tick(&mut h).unwrap();
    within_limits(&mut h, 2_000);
    h.present = true;
    h.shown = [Rgb::default(); 8];
    h.seen.clear();
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [BLUE; 8]);
    assert_eq!(h.takeovers(), 2, "software control again");
}

#[test]
fn a_short_dropout_is_noticed_through_the_reconnect_event() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.shown = [Rgb::default(); 8];
    h.event(WIRELESS, 0x00, &[1, 1, 1]);
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
}

#[test]
fn lighting_goes_dark_when_idle_and_returns_on_use() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    h.event(RGB_EFFECTS, 0x10, &[0]);
    for _ in 0..3 {
        m.tick(&mut h).unwrap();
        assert!(h.took(RGB_EFFECTS, 0x80).is_empty());
    }
    m.tick(&mut h).unwrap();
    assert_eq!(h.took(RGB_EFFECTS, 0x80)[0][..3], [1, 3, 0]);
    m.frame(&[BLUE; 8], &mut h).unwrap();
    assert_eq!(h.shown, [RED; 8], "a sleeping mouse is left alone");
    h.event(RGB_EFFECTS, 0x10, &[1]);
    m.frame(&[BLUE; 8], &mut h).unwrap();
    assert_eq!(h.took(RGB_EFFECTS, 0x80)[1][..2], [1, 1]);
    assert_eq!(h.shown, [BLUE; 8]);
}

#[test]
fn shutdown_releases_only_the_lighting() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.took(RGB_EFFECTS, 0x50)[0][..3], [1, 0, 0]);
    assert_eq!(h.seen.len(), 1);
}

#[test]
fn a_pulled_receiver_is_an_error() {
    let (mut m, mut h) = ready();
    h.unplugged = true;
    let error = m.frame(&[RED; 8], &mut h).unwrap_err();
    assert_eq!(error.code, ErrorCode::Disconnected);
}

#[test]
fn led_places_are_unique_and_on_the_grid() {
    let places: std::collections::HashSet<_> = LEDS.iter().map(|l| (l.1, l.2)).collect();
    assert_eq!(places.len(), LEDS.len());
    assert!(LEDS.iter().all(|l| l.1 < 7 && l.2 < 3));
}

/// G HUB's requests carry another software id; the mouse's answers reach us too.
#[test]
fn colours_painted_over_by_another_program_return_with_the_next_frame() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    // It never gets to keep the mouse, however often it tries.
    for _ in 0..100 {
        h.shown = [BLUE; 8];
        h.seen.clear();
        h.event(PER_LED, 0x7A, &[]);
        h.event(RGB_EFFECTS, 0x5A, &[1, 3, 5]);
        m.frame(&[RED; 8], &mut h).unwrap();
        assert_eq!(h.shown, [RED; 8]);
        assert_eq!(h.takeovers(), 0, "no new take-over");
    }
}

#[test]
fn an_effect_of_another_program_is_ended_but_not_on_every_frame() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    for _ in 0..30 {
        // Software id 0xA; with id 0 this would be the idle event.
        h.event(RGB_EFFECTS, 0x1A, &[0]);
        m.frame(&[RED; 8], &mut h).unwrap();
    }
    let ended = h.took(RGB_EFFECTS, 0x10);
    assert!((3..=4).contains(&ended.len()), "{}", ended.len());
    assert!(ended.iter().all(|d| d[..2] == [0xFF, 6]));
    assert_eq!(h.took(PER_LED, 0x70).len(), 30);
}

#[test]
fn reading_and_dpi_by_another_program_cause_no_traffic() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    h.event(RGB_EFFECTS, 0x0A, &[0]);
    h.event(RGB_EFFECTS, 0x8A, &[1, 3]);
    h.event(RGB_EFFECTS, 0x5A, &[0, 3, 5]);
    h.event(PROFILES, 0x2A, &[2]);
    for _ in 0..6 {
        m.frame(&[RED; 8], &mut h).unwrap();
    }
    assert!(h.seen.is_empty());
}

#[test]
fn beside_another_program_colours_are_repeated_every_second() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.event(PER_LED, 0x1A, &[]);
    m.tick(&mut h).unwrap();
    h.shown = [BLUE; 8];
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
}

#[test]
fn a_refused_frame_does_not_lose_the_mouse() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    h.busy_commits = 70;
    m.frame(&[BLUE; 8], &mut h).unwrap();
    m.frame(&[BLUE; 8], &mut h).unwrap();
    assert_eq!(h.shown, [BLUE; 8]);
    assert!(h.took(RGB_EFFECTS, 0x50).is_empty());
}

#[test]
fn colours_are_sent_once_while_the_mouse_is_busy_showing_the_last_ones() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    h.busy_commits = 20;
    m.frame(&[BLUE; 8], &mut h).unwrap();
    assert_eq!(h.shown, [BLUE; 8]);
    assert_eq!(h.took(PER_LED, 0x10).len(), 2);
    assert_eq!(h.took(PER_LED, 0x70).len(), 21);
}

/// A call that outlasts the service's limit restarts the module, and the lights
/// stand still meanwhile.
#[test]
fn a_call_ends_before_the_service_gives_up() {
    struct Slow(Fake);
    impl Hid for Slow {
        fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            Ok(())
        }
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.0.write(r)
        }
        fn read(&mut self, n: usize, ms: i32) -> Result<Vec<u8>, ModuleError> {
            std::thread::sleep(std::time::Duration::from_millis(ms as u64 * 4));
            self.0.read(n, ms)
        }
        fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.0.send_feature(r)
        }
        fn get_feature(&mut self, r: &[u8], n: usize) -> Result<Vec<u8>, ModuleError> {
            self.0.get_feature(r, n)
        }
    }
    let (mut m, h) = ready();
    let mut h = Slow(h);
    m.frame(&[RED; 8], &mut h).unwrap();
    h.0.busy_commits = usize::MAX;
    for _ in 0..3 {
        let start = std::time::Instant::now();
        m.frame(&[BLUE; 8], &mut h).unwrap();
        m.tick(&mut h).unwrap();
        assert!(start.elapsed().as_millis() < 1900);
    }
}

/// G HUB starts, stops or switches the profile: the mouse still accepts colours,
/// but no longer shows them.
#[test]
fn lighting_that_was_taken_away_silently_is_taken_back_within_a_second() {
    for control in [[0, 0], [3, 2], [1, 1]] {
        let (mut m, mut h) = ready();
        m.frame(&[RED; 8], &mut h).unwrap();
        h.seen.clear();
        h.control = control;
        m.tick(&mut h).unwrap();
        assert_eq!(h.control, [3, 5], "{control:?}");
        assert_eq!(h.took(PER_LED, 0x70).len(), 1);
        within_limits(&mut h, 2_000);
    }
}

#[test]
fn a_seen_take_over_or_profile_switch_is_answered_with_the_next_frame() {
    for (feature, function, data) in [(RGB_EFFECTS, 0x5A, [1, 0, 0]), (PROFILES, 0x1A, [2, 0, 0])] {
        let (mut m, mut h) = ready();
        m.frame(&[RED; 8], &mut h).unwrap();
        h.control = [0, 0];
        h.event(feature, function, &data);
        m.frame(&[RED; 8], &mut h).unwrap();
        assert_eq!(h.control, [3, 5]);
    }
}

#[test]
fn a_program_with_our_software_id_is_noticed_too() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    h.shown = [BLUE; 8];
    h.event(PER_LED, 0x77, &[]);
    m.frame(&[RED; 8], &mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
}

#[test]
fn a_mouse_that_does_not_tell_who_holds_the_lighting_is_not_taken_over_every_second() {
    let (mut m, mut h) = ready();
    h.readable = false;
    m.frame(&[RED; 8], &mut h).unwrap();
    h.seen.clear();
    for _ in 0..5 {
        m.tick(&mut h).unwrap();
    }
    assert_eq!(h.takeovers(), 0);
}

#[test]
fn a_dark_mouse_lights_up_again_without_the_activity_event() {
    // Either another program woke it, or it slept so deeply that it restarted.
    for deep in [false, true] {
        let (mut m, mut h) = ready();
        m.frame(&[RED; 8], &mut h).unwrap();
        h.event(RGB_EFFECTS, 0x10, &[0]);
        for _ in 0..6 {
            m.tick(&mut h).unwrap();
        }
        m.frame(&[BLUE; 8], &mut h).unwrap();
        assert_eq!(h.shown, [RED; 8], "dark");
        if deep {
            h.present = false;
            m.tick(&mut h).unwrap();
            h.present = true;
            h.control = [0, 0];
        } else {
            h.control = [3, 5];
        }
        m.tick(&mut h).unwrap();
        m.frame(&[BLUE; 8], &mut h).unwrap();
        assert_eq!((h.shown, h.control), ([BLUE; 8], [3, 5]), "deep: {deep}");
    }
}

#[test]
fn the_logitech_module_hands_a_g502x_on_the_shared_receiver_to_this_driver() {
    let (mut m, mut h) = (crate::Logitech::default(), Fake::new(1));
    let caps = m.initialize(&info_for(0), &mut h).unwrap();
    assert_eq!(caps.name, "Logitech G502 X PLUS");
    assert_eq!(m.tick_interval_ms(), Some(1000));
    m.frame(&[RED; 8], &mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
    h.shown = [BLUE; 8];
    h.event(WIRELESS, 0x00, &[1, 1, 1]);
    m.tick(&mut h).unwrap();
    assert_eq!(h.shown, [RED; 8]);
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.control[0], 0);
    let caps = m.initialize(&info_for(1), &mut Fake::new(0xFF)).unwrap();
    assert_eq!(caps.layout.leds.len(), 8);
}

#[test]
fn the_lighting_is_handed_back_however_long_ago_the_last_frame_was() {
    let (mut m, mut h) = ready();
    m.frame(&[RED; 8], &mut h).unwrap();
    m.mouse.as_mut().unwrap().link.deadline = Some(std::time::Instant::now());
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.control, [0, 0]);
}
