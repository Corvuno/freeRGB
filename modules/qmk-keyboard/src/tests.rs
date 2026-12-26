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

/// A recorded exchange without the commands this port leaves out.
fn without(name: &str, commands: &[&[u8]]) -> Vec<(char, Vec<u8>)> {
    let steps: Vec<_> = Replay::section(name).steps.collect();
    steps
        .chunks(2)
        .filter(|pair| !commands.iter().any(|c| pair[0].1[1..].starts_with(c)))
        .flatten()
        .cloned()
        .collect()
}

fn keyboard(vid: u16, pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface: 1,
        usage_page: USAGE_PAGE,
        usage: USAGE,
        product: None,
    }
}

/// The recording ends with black, red, green and blue on lights 4 to 7.
fn colors() -> Vec<Rgb> {
    let mut colors = pattern(14);
    let rgb = |r, g, b| Rgb { r, g, b };
    colors[3..7].copy_from_slice(&[rgb(0, 0, 0), rgb(255, 0, 0), rgb(0, 255, 0), rgb(0, 0, 255)]);
    colors
}

fn replay(kind: &str, device: &InterfaceInfo, left_out: &[&[u8]]) -> Capabilities {
    let mut steps = without(&format!("{kind} open"), left_out);
    steps.extend(without(&format!("{kind} mode"), &[]));
    let mut hid = Replay {
        steps: steps.into_iter(),
    };
    let mut module = QmkKeyboard::default();
    let caps = module.initialize(device, &mut hid).unwrap();
    hid.done();
    caps.layout.validate().unwrap();
    assert_eq!(caps.layout.leds.len(), 14);

    let mut steps = without(&format!("{kind} frame"), &[]);
    if kind == "vial" {
        // Upstream sends leftovers from its stack behind the last colour.
        steps[2].1[6 + 5 * 3..].fill(0);
    }
    let mut hid = Replay {
        steps: steps.into_iter(),
    };
    module.frame(&colors(), &mut hid).unwrap();
    hid.done();
    caps
}

#[test]
fn vial_reports_equal_the_recording() {
    // Left out: the VialRGB version and brightness limit, only displayed.
    let caps = replay("vial", &keyboard(0x2E8A, 0x0011), &[&[0x08, 0x40]]);
    assert_eq!((caps.layout.width, caps.layout.height), (5, 3));
    assert_eq!(caps.layout.leds[0].name, "Key: A");
    assert_eq!(caps.layout.leds[13].pos, (3, 2));
}

#[test]
fn keychron_reports_equal_the_recording() {
    // Left out: the receiver query and two versions, only displayed.
    let caps = replay(
        "keychron",
        &keyboard(KEYCHRON_VID, 0x0106),
        &[&[0xB2], &[0x01], &[0xA0]],
    );
    assert_eq!(caps.firmware.as_deref(), Some("1.2.3"));
    assert_eq!(caps.layout.leds[0].name, "Key: A");
}

#[test]
fn only_listed_keyboards_are_claimed() {
    let module = QmkKeyboard::default();
    for device in list_devices() {
        let id = |key: &str| device[key].as_u64().unwrap() as u16;
        assert!(module.identify(&keyboard(id("vid"), id("pid"))).supported);
    }
    assert!(!module.identify(&keyboard(KEYCHRON_VID, 0xFFFF)).supported);
    let mut typing = keyboard(KEYCHRON_VID, 0x0106);
    (typing.usage_page, typing.usage) = (1, 6);
    assert!(!module.identify(&typing).supported);
}

#[test]
fn tables_are_sorted_and_complete() {
    assert!(KEYCHRON.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(KEY_NAMES.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(KEYCHRON.iter().all(|d| d.2 < tables::PATCHES.len()));
}

#[test]
fn a_keyboard_without_lighting_support_gets_no_colour_command() {
    // 0xFF is the answer to an unknown command.
    let steps = [vec![0xA1], vec![0xA2], vec![0xA8, 0x01]]
        .into_iter()
        .flat_map(|command| {
            let mut report = vec![0; MSG_LEN + 1];
            report[1..1 + command.len()].copy_from_slice(&command);
            [('W', report), ('R', vec![0xFF; MSG_LEN])]
        })
        .collect::<Vec<_>>();
    let mut hid = Replay {
        steps: steps.into_iter(),
    };
    let mut module = QmkKeyboard::default();
    let result = module.initialize(&keyboard(KEYCHRON_VID, 0x0106), &mut hid);
    assert_eq!(result.unwrap_err().code, ErrorCode::Unsupported);
    hid.done();
}

#[test]
fn lights_without_a_key_and_repeated_keys_get_their_own_name_and_place() {
    let key = |col, code| Some(Key { row: 0, col, code });
    let grid = layout(&[key(0, 44), key(1, 44), None, None, None, key(2, 0xF000)]);
    grid.validate().unwrap();
    let names: Vec<_> = grid.leds.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names[1], format!("{} (2)", names[0]));
    assert_eq!(names[2..], ["LED 3", "LED 4", "LED 5", "LED 6"]);
    assert_eq!((grid.width, grid.height), (3, 2));
}
