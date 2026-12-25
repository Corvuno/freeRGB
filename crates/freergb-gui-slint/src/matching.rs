//! Matches the colours of one device or part to the lights that look right. The
//! user makes it look the same on white and on a dark grey; from that follows
//! one correction for every colour.

use crate::ctx::{on_ui, Ctx};
use crate::dialog::{self, Request};
use crate::i18n::t;
use crate::layout_file;
use crate::ui::Matching;
use freergb_core::{Balance, Curves, Rgb};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

/// The grey of the second step: far from white, but with enough steps left to
/// set each channel.
const DARK: u8 = 64;
/// How much stronger one channel gets than another at the rim of the wheel.
const MOST: f32 = 60.0;
/// The service ends the comparison when it hears nothing for three seconds.
const REFRESH: Duration = Duration::from_secs(1);
/// Where red, green and blue are on the wheel, in degrees.
const HUES: [f32; 3] = [0.0, 120.0, 240.0];
const WHEEL: usize = 440;
/// Shown at the end, among them the ones that a wrong correction spoils first.
const CHECKS: [Rgb; 8] = [
    Rgb::WHITE,
    Rgb::new(255, 0, 0),
    Rgb::new(255, 120, 0),
    Rgb::new(0, 200, 0),
    Rgb::new(100, 197, 162),
    Rgb::new(79, 153, 218),
    Rgb::new(68, 0, 185),
    Rgb::new(180, 40, 160),
];

/// What the user set in one step.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// Place on the wheel, the middle is 0, 0.
    x: f32,
    y: f32,
    /// Percent.
    brightness: f32,
}

const NEUTRAL: Look = Look {
    x: 0.0,
    y: 0.0,
    brightness: 100.0,
};

impl Look {
    /// The share of each channel; the strongest is 1. Equal ways on the wheel
    /// multiply, because that is how a mixture changes to the eye.
    fn shares(&self) -> [f32; 3] {
        let far = self.x.hypot(self.y).min(1.0);
        let hue = self.y.atan2(self.x).to_degrees();
        let amount = far.powf(1.5) * MOST.ln() / 1.5;
        let logs = HUES.map(|h| amount * (hue - h).to_radians().cos());
        let most = logs.into_iter().fold(f32::MIN, f32::max);
        logs.map(|v| (v - most).exp())
    }
}

#[derive(Clone, Copy, Debug)]
struct Match {
    /// What was set while the lights showed white, and then the dark grey.
    white: Look,
    dark: Look,
    /// From a file instead of from the steps.
    given: Option<Curves>,
}

impl Match {
    fn new() -> Self {
        Self {
            white: NEUTRAL,
            dark: NEUTRAL,
            given: None,
        }
    }

    fn white_sent(&self) -> [f32; 3] {
        let level = (self.white.brightness / 100.0).min(1.0);
        self.white.shares().map(|v| v * level)
    }

    /// A part that is dimmer than the others cannot be made brighter, so that
    /// the others are dimmed while it is matched.
    fn others(&self) -> f32 {
        (100.0 / self.white.brightness).min(1.0)
    }

    fn curves(&self) -> Curves {
        if let Some(curves) = self.given {
            return curves;
        }
        let white = self.white_sent();
        let level = f32::from(DARK) / 255.0;
        let more = self.dark.shares().map(|v| v * self.dark.brightness / 100.0);
        let dark = [0, 1, 2].map(|i| white[i] * more[i] * level);
        Curves::through(white, level, dark)
    }

    fn balance(&self) -> Balance {
        Balance {
            curves: Some(self.curves()),
            ..Balance::default()
        }
    }
}

type Save = Box<dyn Fn(&Ctx, Balance)>;

struct Session {
    /// `id`, or `key` and `header`.
    target: Value,
    /// For the name of a file.
    name: String,
    values: Match,
    save: Save,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    g.set_wheel(wheel());
    let colors = CHECKS.map(|c| slint::Color::from_rgb_u8(c.r, c.g, c.b));
    g.set_colors(slint::ModelRc::new(slint::VecModel::from(colors.to_vec())));

    let c = ctx.clone();
    g.on_changed(move |x, y, brightness| {
        let look = Look { x, y, brightness };
        let step = c.ui().global::<Matching>().get_step();
        with(|s| match step {
            0 => s.values.white = look,
            _ => s.values.dark = look,
        });
        show(&c);
    });
    let c = ctx.clone();
    g.on_go(move |step| {
        with(|s| {
            if step < 2 {
                s.values.given = None;
            }
        });
        c.ui().global::<Matching>().set_step(step);
        show(&c);
    });
    let c = ctx.clone();
    g.on_pick(move |index| {
        c.ui().global::<Matching>().set_picked(index);
        send(&c);
    });
    let c = ctx.clone();
    g.on_save(move || {
        let session = SESSION.take();
        close(&c);
        if let Some(s) = session {
            (s.save)(&c, s.values.balance());
        }
    });
    let c = ctx.clone();
    g.on_cancel(move || close(&c));
    g.on_import(import);
    g.on_export(export);

    let c = ctx.clone();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, REFRESH, move || {
        if SESSION.with_borrow(Option::is_some) {
            send(&c);
        }
    });
    // Runs as long as the app.
    std::mem::forget(timer);
}

/// Opens the dialog. `target` names the device or header for `colors.match`.
pub fn start(ctx: &Ctx, name: &str, target: Value, save: impl Fn(&Ctx, Balance) + 'static) {
    SESSION.set(Some(Session {
        target,
        name: name.to_owned(),
        values: Match::new(),
        save: Box::new(save),
    }));
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    g.set_name(name.into());
    g.set_step(0);
    g.set_picked(0);
    g.set_open(true);
    show(ctx);
}

/// Matches a whole device; of a motherboard that is what is on no header.
pub fn start_device(ctx: &Ctx, id: &str, name: &str) {
    let device = id.to_owned();
    start(ctx, name, json!({ "id": id }), move |ctx, balance| {
        set_device(ctx, &device, balance);
    });
}

pub fn set_device(ctx: &Ctx, id: &str, balance: Balance) {
    let params = json!({ "id": id, "balance": balance });
    ctx.act("devices.set_balance", params, "");
}

/// The balance in the settings of a header or device.
pub fn read(value: &Value) -> Balance {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// Whether a balance changes the mixture of colours.
pub fn changes_colors(balance: &Balance) -> bool {
    Balance {
        brightness: 100.0,
        ..*balance
    } != Balance::default()
}

fn with(change: impl FnOnce(&mut Session)) {
    SESSION.with_borrow_mut(|session| session.as_mut().map(change));
}

fn close(ctx: &Ctx) {
    SESSION.set(None);
    ctx.ui().global::<Matching>().set_open(false);
    ctx.act("colors.match", json!({}), "");
}

/// Puts the controls where they belong in this step, and shows it on the lights.
fn show(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    SESSION.with_borrow(|session| {
        let Some(s) = session else { return };
        let look = match g.get_step() {
            0 => s.values.white,
            _ => s.values.dark,
        };
        g.set_x(look.x);
        g.set_y(look.y);
        g.set_brightness(look.brightness);
    });
    send(ctx);
}

fn send(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    let params = SESSION.with_borrow(|session| {
        let s = session.as_ref()?;
        let color = match g.get_step() {
            0 => Rgb::WHITE,
            1 => Rgb::new(DARK, DARK, DARK),
            _ => CHECKS.get(g.get_picked() as usize).copied()?,
        };
        let mut params = s.target.clone();
        params["balance"] = json!(s.values.balance());
        params["color"] = json!(color.to_array());
        params["others"] = json!(s.values.others());
        Some(params)
    });
    let Some(params) = params else { return };
    ctx.call("colors.match", params, |ctx, reply| {
        // Without the service the page behind the dialog says so.
        if let Err(error @ CallError::Rpc { .. }) = reply {
            SESSION.set(None);
            ctx.ui().global::<Matching>().set_open(false);
            ctx.fail(&error);
        }
    });
}

fn export() {
    let file = SESSION.with_borrow(|session| {
        let s = session.as_ref()?;
        Some((s.name.clone(), json!({ "curves": s.values.curves() })))
    });
    let Some((name, content)) = file else { return };
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = t("mainboardRgb.mainboardRgb.export");
    std::thread::spawn(move || {
        let saved = match dialog::choose(&Request::json(&title, Some(&format!("{name}.json")))) {
            Ok(Some(path)) => {
                std::fs::write(path, format!("{content:#}")).map_err(|e| e.to_string())
            }
            Ok(None) => return,
            Err(()) => Err(t("cooling.fancontrol.noDialog")),
        };
        on_ui(move |ctx| match saved {
            Ok(()) => ctx.toast(&t("color.match.exported")),
            Err(error) => ctx.toast_error(&error),
        });
    });
}

fn import() {
    let title = t("mainboardRgb.mainboardRgb.import");
    std::thread::spawn(move || {
        let read = match dialog::choose(&Request::json(&title, None)) {
            Ok(Some(path)) => curves(&path),
            Ok(None) => return,
            Err(()) => Err(t("cooling.fancontrol.noDialog")),
        };
        on_ui(move |ctx| match read {
            Ok(curves) => {
                with(|s| s.values.given = Some(curves));
                ctx.ui().global::<Matching>().set_step(2);
                send(ctx);
            }
            Err(error) => ctx.toast_error(&error),
        });
    });
}

fn curves(path: &Path) -> Result<Curves, String> {
    let unreadable = || t("color.match.unreadable");
    let file = layout_file::read(path).map_err(|_| unreadable())?;
    let curves: Curves =
        serde_json::from_value(file["curves"].clone()).map_err(|_| unreadable())?;
    let balance = Balance {
        curves: Some(curves),
        ..Balance::default()
    };
    if balance.is_valid() {
        Ok(curves)
    } else {
        Err(unreadable())
    }
}

/// A disc with every hue at its rim and white in the middle.
fn wheel() -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(WHEEL as u32, WHEEL as u32);
    let radius = WHEEL as f32 / 2.0;
    for (i, out) in buffer.make_mut_slice().iter_mut().enumerate() {
        let x = (i % WHEEL) as f32 + 0.5 - radius;
        let y = radius - (i / WHEEL) as f32 - 0.5;
        let far = x.hypot(y);
        let edge = (radius - far).clamp(0.0, 1.0);
        if edge > 0.0 {
            let hue = y.atan2(x).to_degrees().rem_euclid(360.0);
            let c = freergb_core::Hsv::new(hue, (far / radius).min(1.0), 1.0).to_rgb();
            let part = |v: u8| (f32::from(v) * edge) as u8;
            *out = Rgba8Pixel::new(part(c.r), part(c.g), part(c.b), (edge * 255.0) as u8);
        }
    }
    Image::from_rgba8_premultiplied(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    /// How different two lights look: by proportion, so that dark colours count,
    /// down to a glow that cannot be seen beside the others.
    fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
        let pairs = a.into_iter().zip(b);
        let worst = pairs.map(|(a, b)| ((a + 0.004) / (b + 0.004)).ln().abs());
        worst.fold(0.0, f32::max)
    }

    /// Moves the dot and the slider until no small move brings the part closer.
    fn by_eye(mut look: Look, off: impl Fn(Look) -> f32) -> Look {
        let mut best = off(look);
        let mut step = 0.25;
        while step > 0.004 {
            let mut moved = false;
            for (x, y, b) in (0..27).map(|i| (i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1)) {
                let next = Look {
                    x: look.x + x as f32 * step,
                    y: look.y + y as f32 * step,
                    brightness: (look.brightness * (1.0 + b as f32 * step)).clamp(10.0, 300.0),
                };
                if next.x.hypot(next.y) <= 1.0 && off(next) < best - 1e-4 {
                    (best, look, moved) = (off(next), next, true);
                }
            }
            if !moved {
                step /= 2.0;
            }
        }
        // Nobody hits the exact place.
        Look {
            x: (look.x * 100.0).round() / 100.0,
            y: (look.y * 100.0).round() / 100.0,
            brightness: look.brightness.round(),
        }
    }

    #[test]
    fn matching_white_and_dark_makes_all_colours_right() {
        let good = Leds {
            strength: [1.0; 3],
            fade: [2.0; 3],
        };
        for (name, strength, fade) in [
            ("right already", [1.0; 3], [2.0; 3]),
            ("weak blue", [1.0, 1.0, 0.4], [2.0; 3]),
            ("strong green", [1.0, 2.0, 1.0], [2.0; 3]),
            ("wrong curve", [1.0; 3], [1.2, 1.2, 2.2]),
            (
                "weak blue and wrong curve",
                [1.2, 1.2, 0.6],
                [1.1, 1.3, 2.0],
            ),
            ("dimmer", [0.5, 0.5, 0.5], [2.0; 3]),
        ] {
            let bad = Leds { strength, fade };
            let mut m = Match::new();
            let off = |m: &Match, color: Rgb| {
                let wanted = good.show(color.scaled(m.others()));
                apart(bad.show(m.balance().apply(color)), wanted)
            };
            m.white = by_eye(m.white, |white| off(&Match { white, ..m }, Rgb::WHITE));
            let grey = Rgb::new(DARK, DARK, DARK);
            m.dark = by_eye(m.dark, |dark| off(&Match { dark, ..m }, grey));
            for color in CHECKS {
                let far = off(&m, color);
                assert!(far < 0.1, "{name} {color:?}: {far} with {m:?}");
            }
        }
    }

    #[test]
    fn untouched_controls_change_nothing() {
        let balance = Match::new().balance();
        for color in CHECKS {
            assert_eq!(balance.apply(color), color);
        }
        assert!(balance.is_valid());
    }

    #[test]
    fn every_place_of_the_controls_is_valid() {
        for angle in 0..12 {
            for (brightness, far) in [(10.0, 1.0), (300.0, 1.0), (100.0, 0.3)] {
                let a = (angle as f32 * 30.0).to_radians();
                let look = Look {
                    x: far * a.cos(),
                    y: far * a.sin(),
                    brightness,
                };
                let m = Match {
                    white: look,
                    dark: look,
                    given: None,
                };
                assert!(m.balance().is_valid(), "{look:?}");
                assert_eq!(read(&json!(m.balance())), m.balance());
            }
        }
    }
}
