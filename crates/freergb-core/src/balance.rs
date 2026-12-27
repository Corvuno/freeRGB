//! Matches the colours of one device or part to those of the others.

use crate::Rgb;
use serde::{Deserialize, Serialize};

/// Percent of red, green and blue in mixed colours, and the brightness.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Balance {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub brightness: f32,
    /// From matching by eye. Takes the place of red, green and blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curves: Option<Curves>,
}

/// How each channel follows its value `v` in `0..=1`: `gain * v ^ power`. The
/// gain makes up for a channel that is too strong, the power for one that fades
/// in another way than on the other devices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curves {
    pub gain: [f32; 3],
    pub power: [f32; 3],
    /// Single colours that need something else than the curves give.
    #[serde(default, skip_serializing_if = "Spots::is_empty")]
    pub spots: Spots,
}

/// A colour that is corrected on its own after the curves. Each channel is
/// multiplied by its `gain`; `add` puts in a share of the strongest channel, for
/// a channel that the colour does not have.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub color: [u8; 3],
    pub gain: [f32; 3],
    #[serde(default)]
    pub add: [f32; 3],
}

impl Spot {
    const GAIN: std::ops::RangeInclusive<f32> = 0.001..=4.0;

    fn is_valid(&self) -> bool {
        self.color.iter().any(|v| *v > 0)
            && self.gain.iter().all(|v| Self::GAIN.contains(v))
            && self.add.iter().all(|v| (0.0..=1.0).contains(v))
    }
}

/// Up to eight corrected colours. In between, a colour gets most from the ones it
/// resembles, so a spot with nothing to correct keeps its surroundings as they
/// are. White and greys always follow the curves alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Spot>", into = "Vec<Spot>")]
pub struct Spots([Option<Spot>; 8]);

impl TryFrom<Vec<Spot>> for Spots {
    type Error = String;

    fn try_from(list: Vec<Spot>) -> Result<Self, String> {
        let mut spots = Self::default();
        if list.len() > spots.0.len() {
            return Err(format!("more than {} spots", spots.0.len()));
        }
        for (slot, spot) in spots.0.iter_mut().zip(list) {
            *slot = Some(spot);
        }
        Ok(spots)
    }
}

impl From<Spots> for Vec<Spot> {
    fn from(spots: Spots) -> Self {
        spots.iter().collect()
    }
}

impl Spots {
    pub fn iter(&self) -> impl Iterator<Item = Spot> + '_ {
        self.0.iter().copied().flatten()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    /// Changes what the curves made of `color`.
    fn apply(&self, color: [u8; 3], sent: [f32; 3]) -> [f32; 3] {
        if self.is_empty() || color == [0; 3] {
            return sent;
        }
        let hue = mixture(color);
        let nearness = |other: [f32; 3]| {
            let apart: f32 = (0..3).map(|i| (hue[i] - other[i]).powi(2)).sum();
            1.0 / (apart * apart).max(1e-9)
        };
        // White has nothing to correct.
        let mut total = nearness([1.0; 3]);
        let (mut logs, mut add) = ([0.0; 3], [0.0; 3]);
        for spot in self.iter() {
            let near = nearness(mixture(spot.color));
            total += near;
            for i in 0..3 {
                logs[i] += near * spot.gain[i].ln();
                add[i] += near * spot.add[i];
            }
        }
        let top = sent.into_iter().fold(0.0, f32::max);
        [0, 1, 2].map(|i| sent[i] * (logs[i] / total).exp() + (top - sent[i]) * add[i] / total)
    }
}

/// A colour without its brightness: the strongest channel is 1.
fn mixture(color: [u8; 3]) -> [f32; 3] {
    let top = color.into_iter().max().unwrap_or(0).max(1);
    color.map(|v| f32::from(v) / f32::from(top))
}

impl Curves {
    pub const POWER: std::ops::RangeInclusive<f32> = 0.2..=6.0;
    pub const NONE: Self = Self {
        gain: [1.0; 3],
        power: [1.0; 3],
        spots: Spots([None; 8]),
    };

    /// The curves through two matched colours: what white has to be sent as, and
    /// what a grey of the level `dark` has to be sent as, all in `0..=1`.
    pub fn through(white: [f32; 3], dark: f32, sent: [f32; 3]) -> Self {
        let power = |i: usize| {
            let share = sent[i].max(1e-6) / white[i].max(1e-6);
            let power = share.ln() / dark.ln();
            power.clamp(*Self::POWER.start(), *Self::POWER.end())
        };
        Self {
            gain: white.map(|v| v.clamp(0.0, 1.0)),
            power: [power(0), power(1), power(2)],
            spots: Spots::default(),
        }
    }

    fn is_valid(&self) -> bool {
        self.gain.iter().all(|v| (0.0..=1.0).contains(v))
            && self.power.iter().all(|v| Self::POWER.contains(v))
            && self.spots.iter().all(|s| s.is_valid())
    }

    fn apply(&self, color: Rgb, brightness: f32) -> Rgb {
        let values = color.to_array();
        let sent = [0, 1, 2].map(|i| {
            let v = f32::from(values[i]) / 255.0;
            self.gain[i] * v.powf(self.power[i])
        });
        let sent = self.spots.apply(values, sent);
        let [r, g, b] = sent.map(|v| (v * brightness * 255.0).round() as u8);
        Rgb::new(r, g, b)
    }
}

fn full() -> f32 {
    100.0
}

fn is_full(percent: &f32) -> bool {
    *percent == full()
}

impl Default for Balance {
    fn default() -> Self {
        Self {
            red: full(),
            green: full(),
            blue: full(),
            brightness: full(),
            curves: None,
        }
    }
}

impl Balance {
    pub fn is_valid(self) -> bool {
        [self.red, self.green, self.blue, self.brightness]
            .iter()
            .all(|v| (0.0..=100.0).contains(v))
            && self.curves.is_none_or(|c| c.is_valid())
    }

    /// The same for a colour whose channels are in the order `from`.
    pub fn reordered(self, from: [u8; 3]) -> Self {
        fn picked<T: Copy>(v: [T; 3], from: [u8; 3]) -> [T; 3] {
            from.map(|i| v[usize::from(i)])
        }
        let pick = |v: [f32; 3]| picked(v, from);
        let spot = |s: Spot| Spot {
            color: picked(s.color, from),
            gain: pick(s.gain),
            add: pick(s.add),
        };
        let [red, green, blue] = pick([self.red, self.green, self.blue]);
        Self {
            red,
            green,
            blue,
            curves: self.curves.map(|c| Curves {
                gain: pick(c.gain),
                power: pick(c.power),
                spots: Spots(c.spots.0.map(|s| s.map(spot))),
            }),
            ..self
        }
    }

    /// With curves every channel follows its own. Without, changes the mixture, in which the strongest channel stays as strong as it
    /// was, so that pure colours stay as they are. Then dims the result.
    pub fn apply(self, color: Rgb) -> Rgb {
        if let Some(curves) = &self.curves {
            return curves.apply(color, self.brightness / 100.0);
        }
        let strongest = |v: [f32; 3]| v[0].max(v[1]).max(v[2]);
        let old = color.to_array().map(f32::from);
        let new = [old[0] * self.red, old[1] * self.green, old[2] * self.blue];
        let top = strongest(new);
        // Black, or a pure colour of a channel that mixtures leave out.
        let (mixed, scale) = if top <= 0.0 {
            (old, 1.0)
        } else {
            (new, strongest(old) / top)
        };
        let scale = scale * self.brightness / 100.0;
        let [r, g, b] = mixed.map(|v| (v * scale).round() as u8);
        Rgb::new(r, g, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: f32 = 64.0 / 255.0;

    /// LEDs that show `strength * v ^ fade` for each channel.
    struct Leds {
        strength: [f32; 3],
        fade: [f32; 3],
    }

    impl Leds {
        fn show(&self, sent: Rgb) -> [f32; 3] {
            let v = sent.to_array().map(|v| f32::from(v) / 255.0);
            [0, 1, 2].map(|i| self.strength[i] * v[i].powf(self.fade[i]))
        }

        /// What has to be sent to look like `seen`.
        fn sent(&self, seen: [f32; 3]) -> [f32; 3] {
            [0, 1, 2].map(|i| (seen[i] / self.strength[i]).powf(1.0 / self.fade[i]))
        }
    }

    #[test]
    fn two_matches_make_every_colour_right_whatever_is_wrong() {
        let good = Leds {
            strength: [1.0, 1.0, 1.0],
            fade: [2.0, 2.0, 2.0],
        };
        let weak_blue = [2.0, 2.0, 1.0];
        let other_curves = [0.9, 1.1, 1.8];
        for (name, strength, fade) in [
            ("weak channel", weak_blue, [2.0; 3]),
            ("wrong curve", [1.0; 3], other_curves),
            ("both", weak_blue, other_curves),
            ("one curve, too green", [1.0, 1.7, 1.2], [1.0; 3]),
        ] {
            let bad = Leds { strength, fade };
            let white = bad.sent(good.show(Rgb::WHITE));
            let dark = bad.sent(good.show(Rgb::new(64, 64, 64)));
            let balance = Balance {
                curves: Some(Curves::through(white, DARK, dark)),
                ..Balance::default()
            };
            assert!(balance.is_valid(), "{name}");
            for color in [
                Rgb::WHITE,
                Rgb::new(0, 200, 0),
                Rgb::new(100, 197, 162),
                Rgb::new(68, 0, 185),
                Rgb::new(115, 63, 249),
                Rgb::new(79, 153, 218),
                Rgb::new(255, 120, 0),
            ] {
                let (seen, wanted) = (bad.show(balance.apply(color)), good.show(color));
                for i in 0..3 {
                    let off = (seen[i] - wanted[i]).abs();
                    assert!(off < 0.02, "{name} {color:?}: {seen:?} for {wanted:?}");
                }
            }
        }
    }

    #[test]
    fn no_curves_change_nothing_and_black_stays_black() {
        let same = Balance {
            curves: Some(Curves::NONE),
            ..Balance::default()
        };
        for color in [Rgb::BLACK, Rgb::new(1, 2, 3), Rgb::new(255, 9, 130)] {
            assert_eq!(same.apply(color), color);
        }
        let deep = Curves::through([1.0, 0.5, 0.8], DARK, [0.01, 0.5, 0.2]);
        assert_eq!(deep.apply(Rgb::BLACK, 1.0), Rgb::BLACK);
        assert!(deep.is_valid());
    }

    #[test]
    fn a_spot_changes_its_colour_and_leaves_the_others() {
        let purple = [68, 0, 185];
        let others = [[0, 200, 0], [255, 0, 0], [100, 197, 162], [79, 153, 218]];
        let none = |color| Spot {
            color,
            gain: [1.0; 3],
            add: [0.0; 3],
        };
        let mut list = vec![Spot {
            color: purple,
            gain: [0.5, 1.0, 1.0],
            add: [0.0, 0.1, 0.0],
        }];
        list.extend(others.map(none));
        let balance = Balance {
            curves: Some(Curves {
                spots: Spots::try_from(list.clone()).unwrap(),
                ..Curves::NONE
            }),
            ..Balance::default()
        };
        assert!(balance.is_valid());
        let show = |[r, g, b]: [u8; 3]| balance.apply(Rgb::new(r, g, b)).to_array();
        assert_eq!(show(purple), [34, 19, 185]);
        // Darker, it is still the same colour.
        assert_eq!(show([34, 0, 92]), [17, 9, 92]);
        for color in others.into_iter().chain([[255; 3], [40; 3], [0; 3]]) {
            assert_eq!(show(color), color);
        }
        let near = show([90, 20, 200]);
        assert!((45..70).contains(&near[0]), "{near:?}");

        // The same with the channels in another order.
        let wired = balance.reordered([2, 0, 1]);
        assert_eq!(wired.apply(Rgb::new(185, 68, 0)), Rgb::new(185, 34, 19));

        let text = serde_json::to_string(&balance).unwrap();
        assert_eq!(serde_json::from_str::<Balance>(&text).unwrap(), balance);
        list.resize(9, none([1, 2, 3]));
        assert!(Spots::try_from(list).is_err());
    }

    #[test]
    fn older_settings_are_read_and_new_ones_come_back() {
        let old: Balance = serde_json::from_str(r#"{"red":2.77,"green":2.77,"blue":100}"#).unwrap();
        assert_eq!(old.curves, None);
        let new = Balance {
            curves: Some(Curves::through([1.0, 0.9, 0.8], DARK, [0.2, 0.1, 0.2])),
            ..Balance::default()
        };
        let text = serde_json::to_string(&new).unwrap();
        assert_eq!(serde_json::from_str::<Balance>(&text).unwrap(), new);
    }
}
