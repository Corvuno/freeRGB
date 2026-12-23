//! Bounded keyboard lighting overlay. No OS hooks, text, device I/O or GUI types.
use freergb_core::{Frame, LedLayout, Rgb};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactiveConfig {
    #[serde(default = "version")]
    pub version: u32,
    pub enabled: bool,
    pub color: Rgb,
    pub fade_ms: u32,
    /// ISO's Enter-adjacent key uses usage 0x32 rather than ANSI's 0x31.
    pub iso: bool,
    /// Explicit target keyboard IDs; never implicitly illuminate other devices.
    pub devices: BTreeSet<String>,
}
fn version() -> u32 {
    1
}
impl Default for ReactiveConfig {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: false,
            color: Rgb::WHITE,
            fade_ms: 650,
            iso: true,
            devices: BTreeSet::new(),
        }
    }
}
impl ReactiveConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !(50..=5000).contains(&self.fade_ms)
            || self.devices.len() > 64
            || self
                .devices
                .iter()
                .any(|id| id.is_empty() || id.len() > 1024 || id.chars().any(char::is_control))
        {
            return Err("invalid keyboard reactive configuration (version 1, fade 50..5000 ms, at most 64 device IDs)".into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct KeyPulses {
    keys: BTreeMap<u16, u64>,
}
impl KeyPulses {
    pub fn clear(&mut self) {
        self.keys.clear();
    }
    pub fn press(&mut self, usage: u16, now_ms: u64) {
        if (4..=0x73).contains(&usage) || (0xe0..=0xe7).contains(&usage) {
            self.keys.insert(usage, now_ms);
        }
    }
    pub fn expire(&mut self, now_ms: u64, fade_ms: u32) {
        self.keys
            .retain(|_, at| now_ms >= *at && now_ms - *at < u64::from(fade_ms));
    }
    pub fn apply(
        &self,
        config: &ReactiveConfig,
        map: &BTreeMap<u16, usize>,
        frame: &mut Frame,
        now_ms: u64,
    ) {
        for (&usage, &at) in &self.keys {
            let usage = if config.iso && usage == 0x31 {
                0x32
            } else {
                usage
            };
            let Some(&index) = map.get(&usage) else {
                continue;
            };
            let Some(age) = now_ms.checked_sub(at) else {
                continue;
            };
            if age >= u64::from(config.fade_ms) {
                continue;
            }
            if let Some(color) = frame.colors_mut().get_mut(index) {
                let alpha = 1.0 - age as f32 / config.fade_ms.max(1) as f32;
                *color = color.lerp(config.color, alpha);
            }
        }
    }
}

/// What a key press does to the keyboard around it: the key itself turns to the
/// ripple colour and holds it for a while, a dark ring runs outwards from it, and
/// a pale swell follows the ring.
#[derive(Default)]
pub struct KeyRipples {
    presses: VecDeque<(u16, u64)>,
}
impl KeyRipples {
    const LIFE_MS: u64 = 2600;
    /// Fast typing drops the oldest ripple first.
    const MAX: usize = 12;
    /// Key widths per second.
    const PACE: f32 = 16.0;

    /// How much light is taken away, and how much ripple colour is laid over the
    /// rest, `distance` key widths from a key pressed `seconds` ago.
    fn at(distance: f32, seconds: f32) -> (f32, f32) {
        let soft = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        // Neighbours of the key only catch its edge.
        let key = soft(1.0 - distance / 0.9) * soft((2.6 - seconds) / 1.6) * 0.95;
        // Positive once the front has passed.
        let behind = Self::PACE * (seconds - 0.15) - distance;
        let fade = (1.0 - seconds / 1.4).max(0.0);
        let dark = soft(1.0 - behind.abs() / 1.8) * fade * 0.75;
        let swell = soft((behind - 0.8) / 1.6) * soft((8.0 - behind) / 5.0) * fade * 0.4;
        (dark * (1.0 - key), key.max(swell))
    }
    pub fn clear(&mut self) {
        self.presses.clear();
    }
    pub fn press(&mut self, usage: u16, now_ms: u64) {
        if self.presses.len() == Self::MAX {
            self.presses.pop_front();
        }
        self.presses.push_back((usage, now_ms));
    }
    pub fn expire(&mut self, now_ms: u64) {
        self.presses
            .retain(|(_, at)| now_ms >= *at && now_ms - *at < Self::LIFE_MS);
    }
    pub fn apply(
        &self,
        color: Rgb,
        iso: bool,
        map: &BTreeMap<u16, usize>,
        layout: &LedLayout,
        frame: &mut Frame,
        now_ms: u64,
    ) {
        if self.presses.is_empty() {
            return;
        }
        let place = |led: usize| {
            let (x, y) = layout.leds.get(led)?.pos;
            Some((f32::from(x), f32::from(y)))
        };
        let key = |usage: u16| place(*map.get(&usage)?);
        // Layouts use different grids: Q to W is one key across, Q to A one down.
        let pitch = match (key(20), key(26), key(4)) {
            (Some(q), Some(w), Some(a)) => ((w.0 - q.0).abs(), (a.1 - q.1).abs()),
            _ => (1.0, 1.0),
        };
        let pitch = (pitch.0.max(1.0), pitch.1.max(1.0));
        for &(usage, at) in &self.presses {
            let usage = if iso && usage == 0x31 { 0x32 } else { usage };
            let (Some(from), Some(age)) = (key(usage), now_ms.checked_sub(at)) else {
                continue;
            };
            if age >= Self::LIFE_MS {
                continue;
            }
            for (led, shown) in frame.colors_mut().iter_mut().enumerate() {
                let Some(to) = place(led) else {
                    break;
                };
                let distance = ((to.0 - from.0) / pitch.0).hypot((to.1 - from.1) / pitch.1);
                let (dark, pale) = Self::at(distance, age as f32 / 1000.0);
                *shown = shown.lerp(Rgb::BLACK, dark).lerp(color, pale);
            }
        }
    }
}

/// Key map of a keyboard that only names its LEDs, such as "Key: A".
pub fn key_map_from_names(layout: &LedLayout) -> BTreeMap<u16, usize> {
    layout
        .leds
        .iter()
        .enumerate()
        .filter_map(|(index, led)| Some((usage_of_name(led.name.strip_prefix("Key: ")?)?, index)))
        .collect()
}

fn usage_of_name(name: &str) -> Option<u16> {
    // Digits and keypad digits run from 1 to 9 and then 0.
    let digit = |text: &str, one: u16| {
        let n = text.parse::<u16>().ok().filter(|_| text.len() == 1)?;
        Some(one + (n + 9) % 10)
    };
    if let &[letter @ b'A'..=b'Z'] = name.as_bytes() {
        return Some(4 + u16::from(letter - b'A'));
    }
    if let Some(usage) = digit(name, 30) {
        return Some(usage);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=12).contains(&n).then(|| 57 + n);
    }
    if let Some(pad) = name.strip_prefix("Number Pad ") {
        if let Some(usage) = digit(pad, 89) {
            return Some(usage);
        }
        return Some(match pad {
            "/" => 84,
            "*" => 85,
            "-" => 86,
            "+" => 87,
            "Enter" => 88,
            "." => 99,
            _ => return None,
        });
    }
    Some(match name {
        "Enter" => 40,
        "Escape" => 41,
        "Backspace" => 42,
        "Tab" => 43,
        "Space" => 44,
        "-" => 45,
        "=" => 46,
        "[" => 47,
        "]" => 48,
        "\\ (ANSI)" => 0x31,
        "# (ISO)" => 0x32,
        ";" => 51,
        "'" => 52,
        "`" => 53,
        "," => 54,
        "." => 55,
        "/" => 56,
        "Caps Lock" => 57,
        "Print Screen" => 70,
        "Scroll Lock" => 71,
        "Pause/Break" => 72,
        "Insert" => 73,
        "Home" => 74,
        "Page Up" => 75,
        "Delete" => 76,
        "End" => 77,
        "Page Down" => 78,
        "Right Arrow" => 79,
        "Left Arrow" => 80,
        "Down Arrow" => 81,
        "Up Arrow" => 82,
        "Num Lock" => 83,
        "\\ (ISO)" => 100,
        "Menu" => 101,
        "Left Control" => 0xe0,
        "Left Shift" => 0xe1,
        "Left Alt" => 0xe2,
        "Left Windows" => 0xe3,
        "Right Control" => 0xe4,
        "Right Shift" => 0xe5,
        "Right Alt" => 0xe6,
        "Right Windows" => 0xe7,
        _ => return None,
    })
}

/// Physical Windows set-1 scan positions -> USB keyboard page usages. Never VK
/// letters: those would swap physical Y/Z or A/Q on different language layouts.
pub fn scan_to_usage(scan: u16, extended: bool) -> Option<u16> {
    if extended {
        return Some(match scan {
            0x1c => 88,
            0x1d => 0xe4,
            0x35 => 84,
            0x37 => 70,
            0x38 => 0xe6,
            0x47 => 74,
            0x48 => 82,
            0x49 => 75,
            0x4b => 80,
            0x4d => 79,
            0x4f => 77,
            0x50 => 81,
            0x51 => 78,
            0x52 => 73,
            0x53 => 76,
            0x5b => 0xe3,
            0x5c => 0xe7,
            0x5d => 101,
            _ => return None,
        });
    }
    if (0x02..=0x0b).contains(&scan) {
        return Some(30 + scan - 2);
    }
    if (0x3b..=0x44).contains(&scan) {
        return Some(58 + scan - 0x3b);
    }
    Some(match scan {
        0xe1 => 72,
        0x01 => 41,
        0x0c => 45,
        0x0d => 46,
        0x0e => 42,
        0x0f => 43,
        0x10 => 20,
        0x11 => 26,
        0x12 => 8,
        0x13 => 21,
        0x14 => 23,
        0x15 => 28,
        0x16 => 24,
        0x17 => 12,
        0x18 => 18,
        0x19 => 19,
        0x1a => 47,
        0x1b => 48,
        0x1c => 40,
        0x1d => 0xe0,
        0x1e => 4,
        0x1f => 22,
        0x20 => 7,
        0x21 => 9,
        0x22 => 10,
        0x23 => 11,
        0x24 => 13,
        0x25 => 14,
        0x26 => 15,
        0x27 => 51,
        0x28 => 52,
        0x29 => 53,
        0x2a => 0xe1,
        0x2b => 49,
        0x2c => 29,
        0x2d => 27,
        0x2e => 6,
        0x2f => 25,
        0x30 => 5,
        0x31 => 17,
        0x32 => 16,
        0x33 => 54,
        0x34 => 55,
        0x35 => 56,
        0x36 => 0xe5,
        0x37 => 85,
        0x38 => 0xe2,
        0x39 => 44,
        0x3a => 57,
        0x45 => 83,
        0x46 => 71,
        0x47 => 95,
        0x48 => 96,
        0x49 => 97,
        0x4a => 86,
        0x4b => 92,
        0x4c => 93,
        0x4d => 94,
        0x4e => 87,
        0x4f => 89,
        0x50 => 90,
        0x51 => 91,
        0x52 => 98,
        0x53 => 99,
        0x56 => 100,
        0x57 => 68,
        0x58 => 69,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_ripple_leaves_its_key_reaches_the_others_and_fades_out() {
        let layout = LedLayout::strip(20);
        let map = BTreeMap::from([(4, 0)]);
        let mut ripples = KeyRipples::default();
        ripples.press(4, 100);
        ripples.press(5, 100); // Not on this keyboard.
        let base = Rgb::new(0, 0, 200);
        let at = |now| {
            let mut frame = Frame::solid(20, base);
            ripples.apply(Rgb::WHITE, true, &map, &layout, &mut frame, now);
            frame.colors().to_vec()
        };
        assert!(at(100)[0].r > 200);
        assert_eq!(at(100)[1..], [base; 19]);
        // After 0.5 s the dark ring is 5.6 keys out, with the pale swell inside it.
        let later = at(600);
        assert!(later[0].r > 200);
        assert!(later[6].b < 160 && later[3].r > 60);
        assert_eq!(later[9], base);
        // The key stays pale long after the ring has gone.
        assert!(at(100 + 1500)[0].r > 100);
        assert_eq!(at(100 + 1500)[1..], [base; 19]);
        assert_eq!(at(100 + 2600), [base; 20]);
        assert_eq!(at(0), [base; 20]);
        ripples.expire(2700);
        assert!(ripples.presses.is_empty());
        for i in 0..40 {
            ripples.press(4, i);
        }
        assert_eq!(ripples.presses.len(), KeyRipples::MAX);
    }
    #[test]
    fn named_leds_become_physical_keys() {
        for (name, usage) in [
            ("A", 4),
            ("Z", 29),
            ("1", 30),
            ("0", 39),
            ("F1", 58),
            ("F12", 69),
            ("Number Pad 1", 89),
            ("Number Pad 0", 98),
            ("\\ (ANSI)", 0x31),
            ("# (ISO)", 0x32),
            ("\\ (ISO)", 100),
        ] {
            assert_eq!(usage_of_name(name), Some(usage), "{name}");
        }
        for name in ["", "F0", "F13", "Right Fn", "Number Pad 10", "12"] {
            assert_eq!(usage_of_name(name), None, "{name}");
        }
        let mut layout = LedLayout::strip(2);
        layout.leds[1].name = "Key: Q".into();
        assert_eq!(key_map_from_names(&layout), BTreeMap::from([(20, 1)]));
    }
    #[test]
    fn physical_positions_modifiers_and_keypad_are_distinct() {
        assert_eq!(scan_to_usage(0x15, false), Some(28)); // physical Y, even on DE
        assert_eq!(scan_to_usage(0x2c, false), Some(29));
        assert_eq!(scan_to_usage(0x1c, false), Some(40));
        assert_eq!(scan_to_usage(0x1c, true), Some(88));
        assert_eq!(scan_to_usage(0x1d, true), Some(0xe4));
        assert_eq!(scan_to_usage(0x56, false), Some(100));
        assert_eq!(scan_to_usage(0xe1, false), Some(72));
        assert_eq!(scan_to_usage(0x45, false), Some(83));
        assert_eq!(scan_to_usage(0xff, false), None);
    }
    #[test]
    fn overlay_fades_only_mapped_keys_and_clears_on_clock_regression() {
        let mut pulses = KeyPulses::default();
        let config = ReactiveConfig {
            color: Rgb::RED,
            fade_ms: 100,
            ..Default::default()
        };
        let map = BTreeMap::from([(4, 0), (5, 1)]);
        pulses.press(4, 10);
        let mut frame = Frame::solid(2, Rgb::BLUE);
        pulses.apply(&config, &map, &mut frame, 60);
        assert_eq!(frame.colors(), &[Rgb::new(128, 0, 128), Rgb::BLUE]);
        pulses.expire(110, 100);
        let mut frame = Frame::solid(2, Rgb::BLUE);
        pulses.apply(&config, &map, &mut frame, 110);
        assert_eq!(frame, Frame::solid(2, Rgb::BLUE));
        pulses.press(4, 1000);
        pulses.expire(1, 100);
        pulses.apply(&config, &map, &mut frame, 1000);
        assert_eq!(frame, Frame::solid(2, Rgb::BLUE));
    }
    #[test]
    fn iso_and_ansi_enter_adjacent_keys_select_different_leds() {
        let map = BTreeMap::from([(49, 0), (50, 1)]);
        let mut pulses = KeyPulses::default();
        pulses.press(49, 0);
        let mut config = ReactiveConfig {
            color: Rgb::RED,
            ..Default::default()
        };
        let mut frame = Frame::solid(2, Rgb::BLUE);
        pulses.apply(&config, &map, &mut frame, 0);
        assert_eq!(frame.colors(), &[Rgb::BLUE, Rgb::RED]);
        config.iso = false;
        let mut frame = Frame::solid(2, Rgb::BLUE);
        pulses.apply(&config, &map, &mut frame, 0);
        assert_eq!(frame.colors(), &[Rgb::RED, Rgb::BLUE]);
    }
}
