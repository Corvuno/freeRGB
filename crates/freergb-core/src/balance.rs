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
        }
    }
}

impl Balance {
    pub fn is_valid(self) -> bool {
        [self.red, self.green, self.blue, self.brightness]
            .iter()
            .all(|v| (0.0..=100.0).contains(v))
    }

    /// Changes the mixture, in which the strongest channel stays as strong as it
    /// was, so that pure colours stay as they are. Then dims the result.
    pub fn apply(self, color: Rgb) -> Rgb {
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
