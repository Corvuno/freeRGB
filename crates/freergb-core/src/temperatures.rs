//! Coarse temperatures for effects that react to the machine's heat.
//! Plain data, no I/O: effects can be tested with synthetic values.

use serde::{Deserialize, Serialize};

/// Hottest current reading per kind of hardware, in °C. It holds no sensor or
/// device names. `None` means that nothing of this kind reports right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Temperatures {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub liquid: Option<f32>,
    pub storage: Option<f32>,
}

impl Temperatures {
    /// Keeps the hotter value; readings outside -50..=150 °C are ignored.
    pub fn raise(slot: &mut Option<f32>, celsius: f64) {
        if (-50.0..=150.0).contains(&celsius) {
            let celsius = celsius as f32;
            *slot = Some(slot.map_or(celsius, |old| old.max(celsius)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_hottest_plausible_reading() {
        let mut slot = None;
        for value in [f64::NAN, 900.0, 40.0, 55.5, 41.0, f64::INFINITY] {
            Temperatures::raise(&mut slot, value);
        }
        assert_eq!(slot, Some(55.5));
    }
}
