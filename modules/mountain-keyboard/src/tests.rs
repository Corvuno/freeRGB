// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

/// Replays one section of tests/data/upstream.txt, which was recorded from the
/// original C++ code: every report has to match, and reads get the recorded
/// answers.
struct Replay {
    steps: std::vec::IntoIter<(char, Vec<u8>)>,
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&text[n..n + 2], 16).unwrap())
        .collect()
}

impl Replay {
    fn section(name: &str) -> Self {
        let steps: Vec<_> = include_str!("../tests/data/upstream.txt")
            .lines()
            .skip_while(|l| l.strip_prefix("S ") != Some(name))
            .skip(1)
            .take_while(|l| !l.starts_with("S "))
            .filter(|l| !l.starts_with("T "))
            .map(|l| (l.chars().next().unwrap(), hex(&l[2..])))
            .collect();
        assert!(!steps.is_empty(), "no section {name}");
        Self {
            steps: steps.into_iter(),
        }
    }

    fn send(&mut self, kind: char, report: &[u8]) -> Result<usize, ModuleError> {
        let (want_kind, want) = self.steps.next().expect("upstream sends nothing more");
        assert_eq!((want_kind, hex_of(&want)), (kind, hex_of(report)));
        Ok(report.len())
    }

    fn answer(&mut self, kind: char, len: usize) -> Result<Vec<u8>, ModuleError> {
        let (want_kind, answer) = self.steps.next().expect("upstream reads nothing more");
        assert_eq!((want_kind, answer.len()), (kind, len));
        Ok(answer)
    }

    fn done(mut self) {
        assert_eq!(self.steps.next(), None, "upstream sends more");
    }
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Hid for Replay {
    fn write(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        self.send('W', report)
    }
    fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.answer('R', len)
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        self.send('F', report)
    }
    fn get_feature(&mut self, _: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        self.answer('G', len)
    }
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        assert!((1..=100).contains(&ms));
        Ok(())
    }
}

/// The colours the recording used.
fn pattern(leds: usize) -> Vec<Rgb> {
    (0..leds)
        .map(|n| Rgb {
            r: (n * 7 + 1) as u8,
            g: (n * 13 + 2) as u8,
            b: (n * 29 + 3) as u8,
        })
        .collect()
}

fn everest() -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid: PID,
        interface: INTERFACE,
        usage_page: USAGE_PAGE,
        usage: USAGE,
        product: None,
    }
}

#[test]
fn only_the_lighting_interface_is_claimed() {
    let module = MountainKeyboard::default();
    assert!(module.identify(&everest()).supported);
    for change in [
        |i: &mut InterfaceInfo| i.pid = 5,
        |i: &mut InterfaceInfo| i.interface = 2,
        |i: &mut InterfaceInfo| i.usage_page = 1,
        |i: &mut InterfaceInfo| i.usage = 2,
    ] {
        let mut other = everest();
        change(&mut other);
        assert!(!module.identify(&other).supported);
    }
}

#[test]
fn every_report_equals_the_recording() {
    let mut module = MountainKeyboard::default();
    let mut hid = Replay::section("mode");
    let caps = module.initialize(&everest(), &mut hid).unwrap();
    caps.layout.validate().unwrap();
    assert_eq!(caps.layout.leds.len(), 150);
    assert_eq!(caps.zones.iter().map(|z| z.leds).sum::<usize>(), 150);
    // Selecting the mode upstream also shows the still dark colours.
    module.frame(&[Rgb::default(); 150], &mut hid).unwrap();
    hid.done();

    let mut colors = pattern(150);
    let mut hid = Replay::section("frame");
    module.frame(&colors, &mut hid).unwrap();
    hid.done();

    let mut hid = Replay::section("one key changed");
    colors[0] = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    module.frame(&colors, &mut hid).unwrap();
    // Nothing changed, nothing sent.
    module.frame(&colors, &mut hid).unwrap();
    hid.done();
    assert!(module
        .frame(&colors[1..], &mut Replay::section("frame"))
        .is_err());
}

#[test]
fn hardware_numbers_are_unique_and_in_range() {
    let split = ZONES[0].1 + ZONES[1].1;
    for (leds, max) in [(&LEDS[..split], KEY_COLORS), (&LEDS[split..], EDGE_COLORS)] {
        let numbers: std::collections::BTreeSet<_> = leds.iter().map(|l| l.3).collect();
        assert_eq!(numbers.len(), leds.len());
        assert!(leds.iter().all(|l| usize::from(l.3) < max));
    }
}
