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

fn device(product: Option<&str>) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid: PID,
        interface: INTERFACE,
        usage_page: USAGE_PAGE,
        usage: USAGE,
        product: product.map(Into::into),
    }
}

#[test]
fn the_shared_usb_id_alone_is_not_enough() {
    let module = LightSalt::default();
    assert!(
        module
            .identify(&device(Some("Light&Salt Keyboard")))
            .supported
    );
    assert!(!module.identify(&device(Some("STM32 Custom HID"))).supported);
    assert!(!module.identify(&device(None)).supported);
    let mut other = device(Some("Light&Salt Keyboard"));
    other.interface = 0;
    assert!(!module.identify(&other).supported);
}

#[test]
fn every_report_equals_the_recording() {
    for model in &MODELS {
        let mut module = LightSalt::default();
        // Without upstream's model query, whose answer is only displayed.
        let mut hid = Replay::section(&format!("{} open", model.class));
        let mode = Replay::section(&format!("{} mode", model.class));
        hid.steps = hid
            .steps
            .skip(2)
            .chain(mode.steps)
            .collect::<Vec<_>>()
            .into_iter();
        let caps = module
            .initialize(&device(Some("Light&Salt")), &mut hid)
            .unwrap();
        hid.done();
        caps.layout.validate().unwrap();
        assert_eq!(caps.name, model.name);
        assert_eq!(caps.firmware.as_deref(), Some("V1.2"));

        let mut hid = Replay::section(&format!("{} frame", model.class));
        module.frame(&pattern(model.leds.len()), &mut hid).unwrap();
        hid.done();
    }
}

#[test]
fn an_unknown_class_gets_no_colour_command() {
    let mut reply = vec![0; REPLY_LEN];
    reply[..5].copy_from_slice(b"other");
    let mut query = vec![0; REPORT_LEN];
    query[1..3].copy_from_slice(&[0xFE, 0xFF]);
    let mut hid = Replay {
        steps: vec![('W', query), ('R', reply)].into_iter(),
    };
    let mut module = LightSalt::default();
    assert!(module
        .initialize(&device(Some("Light&Salt")), &mut hid)
        .is_err());
    hid.done();
}
