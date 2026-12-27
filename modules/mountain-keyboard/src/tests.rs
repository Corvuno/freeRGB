// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::DETECTORS;
use crate::layout_table::{EDGES, KEYS};
use crate::{report, table, MountainKeyboard};
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{ErrorCode, InterfaceInfo, ModuleError};
use std::collections::{HashSet, VecDeque};

/// Records writes and waiting time; optionally fails the nth write.
#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    delay: u64,
    fail_at: Option<usize>,
    /// Answers colour packets with their own first bytes.
    answers: bool,
    /// Lighting mode in the answer to the state question; `None` stays silent.
    mode: Option<u8>,
    questions: usize,
    reads: usize,
    /// Unread reports, 64 at most as on a real system.
    inbox: VecDeque<Vec<u8>>,
    /// A full queue refuses new reports (Linux) instead of dropping old ones (Windows).
    keeps_old: bool,
}

impl Fake {
    fn receive(&mut self, r: Vec<u8>) {
        if self.inbox.len() == 64 {
            if self.keeps_old {
                return;
            }
            self.inbox.pop_front();
        }
        self.inbox.push_back(r);
    }
}

impl Hid for Fake {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        assert!((1..=freergb_module_api::MAX_DELAY_MS).contains(&ms));
        self.delay += ms;
        Ok(())
    }
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        if self.fail_at == Some(self.writes.len()) {
            self.fail_at = None;
            return Err(ModuleError::new(ErrorCode::Timeout, "simulated"));
        }
        if r[1] == 0x11 {
            assert!(r[2..].iter().all(|b| *b == 0), "only the state question");
            self.questions += 1;
            if let Some(mode) = self.mode {
                let mut a = vec![0; 64];
                a[..12].copy_from_slice(&[0x11, 0, 0, 0, 0x57, 0, 0, 0, 6, 0, 1, mode]);
                // A key press may come first.
                self.receive(vec![1; 64]);
                self.receive(a);
            }
            return Ok(r.len());
        }
        self.writes.push(r.to_vec());
        if self.answers {
            self.receive(r[1..].to_vec());
        }
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads += 1;
        Ok(self.inbox.pop_front().unwrap_or_default())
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
        interface: d.interface,
        usage_page: d.usage_page,
        usage: d.usage,
        product: None,
    }
}

fn ready() -> (MountainKeyboard, Fake) {
    let (mut m, mut h) = (MountainKeyboard::default(), Fake::default());
    m.initialize(&info_for(0), &mut h).unwrap();
    h.writes.clear();
    h.delay = 0;
    (m, h)
}

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

#[test]
fn only_the_everest_control_interface_is_supported() {
    assert_eq!(DETECTORS.len(), 3);
    assert!(table::identify(&info_for(0)).supported);
    for row in [1, 2] {
        let id = table::identify(&info_for(row));
        assert!(!id.supported && id.reason.unwrap().contains("not ported"));
    }
    for change in [
        |i: &mut InterfaceInfo| i.interface = 0,
        |i: &mut InterfaceInfo| i.usage_page = 0x0C,
        |i: &mut InterfaceInfo| i.usage = 2,
        |i: &mut InterfaceInfo| i.pid = 2,
    ] {
        let mut i = info_for(0);
        change(&mut i);
        assert!(!table::identify(&i).supported);
        let mut h = Fake::default();
        assert!(MountainKeyboard::default().initialize(&i, &mut h).is_err());
        assert!(h.writes.is_empty(), "no I/O on unsupported interfaces");
    }
}

#[test]
fn layout_is_valid_and_every_led_has_its_own_slot_and_place() {
    let caps = MountainKeyboard::default()
        .initialize(&info_for(0), &mut Fake::default())
        .unwrap();
    caps.layout.validate().unwrap();
    assert_eq!(caps.layout.leds.len(), report::led_count());
    assert_eq!(caps.layout.leds.len(), 104 + 46);
    assert_eq!(caps.zones.iter().map(|z| z.leds).sum::<usize>(), 150);
    let places: HashSet<_> = report::leds().map(|e| (e.2, e.3)).collect();
    assert_eq!(places.len(), 150);
    let slots: HashSet<_> = KEYS.iter().map(|e| e.1).collect();
    assert_eq!(slots.len(), 104);
    assert!(slots.iter().all(|s| 3 * s + 3 <= report::KEY_BYTES));
    let edge: HashSet<_> = EDGES.iter().map(|e| e.1).collect();
    assert_eq!(edge, (0..46).collect());
}

#[test]
fn initialize_selects_custom_mode_and_waits() {
    let (mut m, mut h) = (MountainKeyboard::default(), Fake::default());
    m.initialize(&info_for(0), &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    assert_eq!(h.writes[0].len(), 65);
    assert_eq!(h.writes[0][..8], [0, 0x14, 0, 0, 0, 1, 6, 0]);
    assert!(h.writes[0][8..].iter().all(|b| *b == 0));
    assert_eq!(h.delay, 200);
}

#[test]
fn first_frame_is_a_complete_custom_sequence() {
    let (mut m, mut h) = ready();
    m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    let heads: Vec<_> = h.writes.iter().map(|w| w[..7].to_vec()).collect();
    let mut want = vec![vec![0, 0x14, 0x2C, 0x0A, 0, 0xFF, 100]];
    want.extend((0..7).map(|n| vec![0, 0x14, 0x2C, 0, 1, n, 100]));
    want.extend((0..3).map(|n| vec![0, 0x14, 0xA0, n, 0, 0, 0]));
    want.push(vec![0, 0x14, 0x2C, 0x0A, 0, 0xFF, 100]);
    want.extend((0..3).map(|n| vec![0, 0x14, 0x2D, 0x0A, 0, n, 0xFF]));
    want.extend((0..3).map(|n| vec![0, 0x14, 0xA0, n, 0, 0, 0]));
    assert_eq!(heads, want);
    assert!(h.writes.iter().all(|w| w.len() == 65));
    assert!(h.writes[0][7..].iter().all(|b| *b == 0xFF));
    assert!(h.delay < freergb_module_api::MAX_SEQUENCE_DELAY_MS);
    // Nothing is ever saved to the keyboard (command 0x13).
    assert!(h.writes.iter().all(|w| w[1] == 0x14));
}

#[test]
fn colours_land_in_the_slot_of_their_key_and_edge_light() {
    let (mut m, mut h) = ready();
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; report::led_count()];
    let at = |name: &str| report::leds().position(|e| e.0 == name).unwrap();
    colors[at("Key: Space")] = Rgb { r: 1, g: 2, b: 3 };
    colors[at("Keyboard Edge LED 1")] = Rgb { r: 4, g: 5, b: 6 };
    m.frame(&colors, &mut h).unwrap();
    // Space is slot 41: byte 123, packet 2 offset 9. Edge light 1 is slot 16.
    let nonzero = |head: [u8; 2], packet_at: usize| -> Vec<(usize, u8)> {
        h.writes
            .iter()
            .filter(|w| w[1..3] == head && w[3] != 0x0A || head[1] == 0x2D && w[2] == 0x2D)
            .flat_map(|w| {
                let packet = usize::from(w[packet_at]);
                w[8..]
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| **b != 0)
                    .map(move |(n, b)| (packet * 57 + n, *b))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    assert_eq!(nonzero([0x14, 0x2C], 5), [(123, 1), (124, 2), (125, 3)]);
    assert_eq!(nonzero([0x14, 0x2D], 5), [(48, 4), (49, 5), (50, 6)]);
}

#[test]
fn later_frames_send_only_changed_packets() {
    let (mut m, mut h) = ready();
    let mut colors = vec![RED; report::led_count()];
    m.frame(&colors, &mut h).unwrap();
    h.writes.clear();
    m.frame(&colors, &mut h).unwrap();
    assert!(h.writes.is_empty());
    colors[0] = Rgb { r: 0, g: 9, b: 0 }; // Escape, slot 0
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    assert_eq!(
        h.writes[0][..12],
        [0, 0x14, 0x2C, 0, 1, 0, 100, 0, 0, 9, 0, 255]
    );
}

#[test]
fn a_failed_write_is_followed_by_a_full_frame() {
    let (mut m, mut h) = ready();
    m.slow = 1;
    let colors = vec![RED; report::led_count()];
    m.frame(&colors, &mut h).unwrap();
    let full = h.writes.len();
    h.fail_at = Some(h.writes.len());
    let other = vec![Rgb { r: 0, g: 0, b: 7 }; report::led_count()];
    assert!(m.frame(&other, &mut h).is_err());
    h.writes.clear();
    m.frame(&other, &mut h).unwrap();
    assert_eq!(h.writes.len(), full);
}

#[test]
fn wrong_frames_are_refused_and_shutdown_applies_the_final_colour() {
    let mut h = Fake::default();
    assert!(MountainKeyboard::default()
        .frame(&vec![RED; report::led_count()], &mut h)
        .is_err());
    let (mut m, mut h) = ready();
    assert!(m.frame(&[RED], &mut h).is_err());
    assert!(h.writes.is_empty());
    m.shutdown(Some(RED), &mut h).unwrap();
    assert!(!h.writes.is_empty());
    assert!(m.frame(&vec![RED; report::led_count()], &mut h).is_err());
    let (mut m, mut h) = ready();
    m.shutdown(None, &mut h).unwrap();
    assert!(h.writes.is_empty());
}

#[test]
fn a_running_effect_leaves_time_for_thirty_frames_a_second() {
    let (mut m, mut h) = ready();
    m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    (h.delay, h.writes) = (0, Vec::new());
    let blue = Rgb { r: 0, g: 0, b: 9 };
    m.frame(&vec![blue; report::led_count()], &mut h).unwrap();
    assert_eq!((h.writes.len(), h.delay), (10, 10));
}

#[test]
fn colours_at_rest_are_confirmed_once_at_the_slow_pace() {
    let (mut m, mut h) = ready();
    let colors = vec![Rgb { r: 0, g: 0, b: 9 }; report::led_count()];
    m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    m.frame(&colors, &mut h).unwrap();
    (h.delay, h.writes) = (0, Vec::new());
    for _ in 0..100 {
        m.frame(&colors, &mut h).unwrap();
    }
    assert_eq!((h.writes.len(), h.delay), (10, 50));
}

#[test]
fn a_keyboard_that_cannot_keep_up_gets_the_slow_pace() {
    let (mut m, mut h) = ready();
    m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    let blue = Rgb { r: 0, g: 0, b: 9 };
    h.fail_at = Some(h.writes.len() + 4);
    m.frame(&vec![blue; report::led_count()], &mut h).unwrap();
    assert!(h.delay < 2 * freergb_module_api::MAX_SEQUENCE_DELAY_MS);
    (h.delay, h.writes) = (0, Vec::new());
    m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    assert_eq!((h.writes.len(), h.delay), (10, 50));
}

fn frames(m: &mut MountainKeyboard, h: &mut Fake, n: u8) -> Result<(), ModuleError> {
    (1..=n).try_for_each(|b| m.frame(&vec![Rgb { r: 0, g: 0, b }; report::led_count()], h))
}

/// Seconds of a running effect with 20 frames each.
fn seconds(m: &mut MountainKeyboard, h: &mut Fake, n: usize) -> Result<(), ModuleError> {
    (0..n).try_for_each(|_| {
        frames(m, h, 20)?;
        m.tick(h)
    })
}

#[test]
fn a_running_effect_reads_only_to_check_the_state() {
    for keeps_old in [false, true] {
        let (mut m, mut h) = ready();
        (h.answers, h.mode, h.keeps_old) = (true, Some(6), keeps_old);
        frames(&mut m, &mut h, 200).unwrap();
        assert_eq!(h.reads, 0, "frames alone read nothing");
        seconds(&mut m, &mut h, 60).unwrap();
        assert!(m.state_known);
        // 1200 frames of ten packets, all answered.
        let most = if keeps_old { 6 * 70 } else { 6 * 20 };
        assert!(h.reads <= most, "{} reads", h.reads);
    }
}

#[test]
fn a_freeze_during_an_effect_is_reported() {
    for keeps_old in [false, true] {
        for (answers, mode, text) in [
            (true, Some(0), "own lighting mode 0"),
            (false, None, "no longer answers"),
        ] {
            let (mut m, mut h) = ready();
            (h.answers, h.mode, h.keeps_old) = (true, Some(6), keeps_old);
            seconds(&mut m, &mut h, 60).unwrap();
            (h.answers, h.mode) = (answers, mode);
            let e = seconds(&mut m, &mut h, 15).unwrap_err();
            assert_eq!(e.code, ErrorCode::Timeout);
            assert!(e.message.contains(text), "{}", e.message);
        }
    }
}

#[test]
fn a_lost_state_answer_is_no_fault() {
    let (mut m, mut h) = ready();
    (h.answers, h.mode) = (true, Some(6));
    seconds(&mut m, &mut h, 30).unwrap();
    h.mode = None;
    seconds(&mut m, &mut h, 60).unwrap();
}

#[test]
fn a_keyboard_that_never_answers_is_not_held_to_it() {
    let (mut m, mut h) = ready();
    for mode in [None, Some(0)] {
        h.mode = mode;
        seconds(&mut m, &mut h, 60).unwrap();
        (0..60).for_each(|_| m.tick(&mut h).unwrap());
    }
}

#[test]
fn a_keyboard_that_shows_its_own_lighting_is_reported() {
    let ticks = |m: &mut MountainKeyboard, h: &mut Fake, n| (0..n).try_for_each(|_| m.tick(h));
    for (mode, text) in [
        (Some(0), "own lighting mode 0"),
        (None, "no longer answers"),
    ] {
        let (mut m, mut h) = ready();
        h.mode = Some(6);
        ticks(&mut m, &mut h, 20).unwrap();
        assert_eq!(h.questions, 0, "no question before the first frame");
        frames(&mut m, &mut h, 1).unwrap();
        ticks(&mut m, &mut h, 11).unwrap();
        assert_eq!((h.questions, m.state_known), (1, true));
        // One missed answer is no fault.
        h.mode = mode;
        ticks(&mut m, &mut h, 11).unwrap();
        assert_eq!(m.wrong, 1);
        h.mode = Some(6);
        ticks(&mut m, &mut h, 2).unwrap();
        assert_eq!(m.wrong, 0);
        h.mode = mode;
        let e = ticks(&mut m, &mut h, 15).unwrap_err();
        assert!(e.message.contains(text), "{}", e.message);
        // Connected anew, the keyboard gets our mode and all colours again.
        h.mode = Some(6);
        h.writes.clear();
        m.initialize(&info_for(0), &mut h).unwrap();
        frames(&mut m, &mut h, 1).unwrap();
        assert_eq!(h.writes.len(), 1 + 18);
        ticks(&mut m, &mut h, 20).unwrap();
    }
}

#[test]
fn the_slow_pace_ends_and_lasts_longer_after_each_failure() {
    let (mut m, mut h) = ready();
    let mut b = 0;
    let mut frame = |m: &mut MountainKeyboard, h: &mut Fake| {
        b += 1;
        (h.delay, h.writes) = (0, Vec::new());
        m.frame(&vec![Rgb { r: 0, g: 0, b }; report::led_count()], h)
            .unwrap();
        h.delay
    };
    frame(&mut m, &mut h);
    for length in [60, 120] {
        h.fail_at = Some(4);
        frame(&mut m, &mut h);
        (1..length).for_each(|_| m.tick(&mut h).unwrap());
        assert_eq!(frame(&mut m, &mut h), 50);
        m.tick(&mut h).unwrap();
        assert_eq!(frame(&mut m, &mut h), 10);
    }
}

#[test]
fn all_colours_are_sent_anew_every_five_minutes() {
    let (mut m, mut h) = ready();
    h.mode = Some(6);
    frames(&mut m, &mut h, 1).unwrap();
    h.writes.clear();
    (0..299).for_each(|_| m.tick(&mut h).unwrap());
    assert!(h.writes.is_empty());
    m.tick(&mut h).unwrap();
    assert_eq!(h.writes.len(), 18);
}

#[test]
fn reading_the_answer_never_holds_up_a_frame_for_long() {
    let (mut m, mut h) = ready();
    h.answers = true;
    h.mode = Some(6);
    let mut most = 0;
    for second in 0..1200usize {
        for n in 0..19usize {
            h.reads = 0;
            // The colours rest for a while now and then.
            let n = if second % 7 == 0 { 0 } else { second * 19 + n };
            m.frame(&vec![Rgb::new((n % 251) as u8, 1, 2); 150], &mut h)
                .unwrap();
            most = most.max(h.reads);
        }
        m.tick(&mut h).unwrap();
    }
    assert!(most <= 24, "{most} reads in one frame");
}

#[test]
fn a_tick_reads_a_full_queue_in_parts() {
    let (mut m, mut h) = ready();
    (h.answers, h.mode) = (true, Some(6));
    frames(&mut m, &mut h, 20).unwrap();
    for _ in 0..40 {
        h.reads = 0;
        m.tick(&mut h).unwrap();
        assert!(h.reads <= 16);
    }
    assert!(m.state_known);
    assert!(h.questions >= 2);
}

#[test]
fn the_first_change_after_a_rest_takes_the_slow_pace() {
    let (mut m, mut h) = ready();
    for _ in 0..20 {
        m.frame(&vec![RED; report::led_count()], &mut h).unwrap();
    }
    (h.delay, h.writes) = (0, Vec::new());
    frames(&mut m, &mut h, 1).unwrap();
    assert_eq!((h.writes.len(), h.delay), (10, 50));
    (h.delay, h.writes) = (0, Vec::new());
    frames(&mut m, &mut h, 2).unwrap();
    assert_eq!((h.writes.len(), h.delay), (10, 10), "one of them is new");
}
