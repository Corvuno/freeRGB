// SPDX-License-Identifier: GPL-2.0-only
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

fn everest(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid,
        interface: INTERFACE,
        usage_page: USAGE_PAGE,
        usage: USAGE,
        product: None,
    }
}

#[test]
fn both_models_are_claimed_on_the_lighting_interface_only() {
    let module = Everest60::default();
    for pid in PIDS {
        assert!(module.identify(&everest(pid)).supported);
        let mut other = everest(pid);
        other.interface = 1;
        assert!(!module.identify(&other).supported);
    }
    assert!(!module.identify(&everest(1)).supported);
}

#[test]
fn every_report_equals_the_recording() {
    let mut module = Everest60::default();
    let mut hid = Replay::section("open");
    let mut select = Replay::section("select");
    hid.steps = hid
        .steps
        .chain(select.steps.by_ref())
        .collect::<Vec<_>>()
        .into_iter();
    let caps = module.initialize(&everest(5), &mut hid).unwrap();
    hid.done();
    caps.layout.validate().unwrap();

    let mut hid = Replay::section("frame");
    // The one number that is corrected here (see PROVENANCE.md): upstream
    // sends "/" with the number of the arrow key.
    let slash = LEDS.iter().position(|l| l.0 == "Key: /").unwrap();
    let mut steps: Vec<_> = hid.steps.collect();
    let entry = HEADER_LEN + slash * 4 % PAYLOAD_LEN;
    let number = &mut steps[2 + slash * 4 / PAYLOAD_LEN * 2].1[entry];
    assert_eq!(*number, 99);
    *number = 94;
    hid.steps = steps.into_iter();
    module.frame(&pattern(LEDS.len()), &mut hid).unwrap();
    hid.done();

    let mut hid = Replay::section("tick");
    assert_eq!(module.tick_interval_ms(), Some(500));
    module.tick(&mut hid).unwrap();
    hid.done();
}

#[test]
fn wrong_frames_are_refused_without_a_report() {
    let mut module = Everest60::default();
    let mut hid = Replay {
        steps: Vec::new().into_iter(),
    };
    assert!(module.frame(&pattern(LEDS.len()), &mut hid).is_err());
    assert_eq!(module.tick_interval_ms(), None);
    assert!(module.initialize(&everest(1), &mut hid).is_err());
}
