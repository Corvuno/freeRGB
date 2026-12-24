//! The two sliders that match the colours of a device or part to the others:
//! from warm to cool, and from green to pink. Both are neutral at 0.

use freergb_core::Balance;
use serde_json::{json, Value};

/// Percent that is left of a channel at the end of a slider.
const LEAST: f32 = 0.2;
pub const END: f32 = 100.0;

fn span() -> f32 {
    (100.0 / LEAST).ln()
}

/// The balance for both sliders. Equal steps multiply, because that is how a
/// mixture changes to the eye.
pub fn balance(warmth: f32, tint: f32) -> Balance {
    let part = |v: f32| v.clamp(-END, END) / END * span();
    let (cool, pink) = (part(warmth), part(tint));
    // Red and green against blue, then red against green.
    let shares = [pink / 2.0, -pink / 2.0, cool];
    let most = shares.into_iter().fold(f32::MIN, f32::max);
    let [red, green, blue] = shares.map(|v| (100.0 * (v - most).exp()).min(100.0));
    Balance {
        red,
        green,
        blue,
        ..Balance::default()
    }
}

/// Where the sliders stand for a balance.
pub fn sliders(balance: &Balance) -> (f32, f32) {
    let [red, green, blue] = [balance.red, balance.green, balance.blue].map(|v| match v {
        v if v <= 0.0 => (LEAST / 100.0).ln(),
        v => (v / 100.0).ln(),
    });
    let place = |v: f32| (v / span() * END).clamp(-END, END);
    (place(blue - (red + green) / 2.0), place(red - green))
}

/// The balance in the settings of a header or device.
pub fn read(value: &Value) -> Balance {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

pub fn write(balance: &Balance) -> Value {
    let short = |v: f32| (f64::from(v) * 1e5).round() / 1e5;
    json!({
        "red": short(balance.red), "green": short(balance.green),
        "blue": short(balance.blue), "brightness": short(balance.brightness),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_changes_nothing() {
        assert_eq!(balance(0.0, 0.0), Balance::default());
        assert_eq!(sliders(&Balance::default()), (0.0, 0.0));
    }

    #[test]
    fn every_place_of_the_sliders_is_found_again() {
        for warmth in [-100.0, -40.0, 0.0, 57.7, 100.0] {
            for tint in [-100.0, -7.0, 0.0, 30.0, 100.0] {
                let sent = read(&write(&balance(warmth, tint)));
                let (w, t) = sliders(&sent);
                assert!((w - warmth).abs() < 0.5, "{warmth} {tint}: {w}");
                assert!((t - tint).abs() < 0.5, "{warmth} {tint}: {t}");
                assert!(sent.is_valid());
            }
        }
    }

    #[test]
    fn each_end_does_what_it_says() {
        let grey = freergb_core::Rgb::new(100, 100, 100);
        let show = |warmth, tint| balance(warmth, tint).apply(grey);
        let cool = show(30.0, 0.0);
        assert!(cool.b > cool.r && cool.r == cool.g);
        let warm = show(-30.0, 0.0);
        assert!(warm.b < warm.r && warm.r == warm.g);
        let pink = show(0.0, 30.0);
        assert!(pink.g < pink.b && pink.g < pink.r);
        let green = show(0.0, -30.0);
        assert!(green.g > green.r && green.g > green.b);
    }

    #[test]
    fn a_setting_of_the_single_hue_slider_keeps_its_colours() {
        let old = read(&json!({"red": 2.77, "green": 2.77, "blue": 100.0}));
        let (warmth, tint) = sliders(&old);
        let new = balance(warmth, tint);
        assert_eq!(tint, 0.0);
        for color in [(68, 0, 185), (115, 63, 249), (79, 153, 218)] {
            let color = freergb_core::Rgb::new(color.0, color.1, color.2);
            assert_eq!(old.apply(color), new.apply(color));
        }
    }
}
