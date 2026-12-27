//! Matches the colours of one device or part to the lights that look right. The
//! user makes it look the same on white and on a dark grey; from that follows
//! one correction for every colour. A colour that is still off gets its own.

use crate::ctx::{on_ui, Ctx};
use crate::dialog::{self, Request};
use crate::i18n::{t, tf};
use crate::layout_file;
use crate::lighting::own_lights;
use crate::ui::Matching;
use freergb_core::{Balance, ColorCorrection, Curves, Rgb, Spot, Spots};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

/// The grey: far from white, but with enough steps left to
/// set each channel.
const DARK: u8 = 64;
/// How much stronger one channel gets than another at an amount of 100.
const MOST: f32 = 60.0;
/// The service ends the comparison when it hears nothing for three seconds.
const REFRESH: Duration = Duration::from_secs(1);
/// Red, green and blue, in degrees.
const HUES: [f32; 3] = [0.0, 120.0, 240.0];
const GREY: Rgb = Rgb::new(DARK, DARK, DARK);
/// These come after white and grey: the ones that a wrong correction spoils first.
const CHECKS: [Rgb; 7] = [
    Rgb::new(255, 0, 0),
    Rgb::new(255, 120, 0),
    Rgb::new(0, 200, 0),
    Rgb::new(100, 197, 162),
    Rgb::new(79, 153, 218),
    Rgb::new(68, 0, 185),
    Rgb::new(180, 40, 160),
];
/// What a channel that a colour lacks gets at most, as a share of the strongest.
const ADDED: f32 = 0.5;

/// What the user set for one colour.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// The tint that is added, in degrees.
    hue: f32,
    /// How much of it, in percent.
    amount: f32,
    /// Percent.
    brightness: f32,
}

const NEUTRAL: Look = Look {
    hue: 0.0,
    amount: 0.0,
    brightness: 100.0,
};

impl Look {
    /// The share of each channel; the strongest is 1. Equal steps
    /// multiply, because that is how a mixture changes to the eye.
    fn shares(&self) -> [f32; 3] {
        let amount = (self.amount / 100.0).clamp(0.0, 1.0);
        let amount = amount.powf(1.5) * MOST.ln() / 1.5;
        let logs = HUES.map(|h| amount * (self.hue - h).to_radians().cos());
        let most = logs.into_iter().fold(f32::MIN, f32::max);
        logs.map(|v| (v - most).exp())
    }

    /// The look that gives these factors, for sliders that open where they were.
    fn of(factors: [f32; 3]) -> Self {
        let logs = factors.map(|v| v.max(1e-6).ln());
        let mean = logs.iter().sum::<f32>() / 3.0;
        let along = |part: fn(f32) -> f32| -> f32 {
            let pairs = HUES.iter().zip(logs);
            let sum: f32 = pairs.map(|(h, v)| part(h.to_radians()) * (v - mean)).sum();
            sum * 2.0 / 3.0
        };
        let (x, y) = (along(f32::cos), along(f32::sin));
        let most = logs.into_iter().fold(f32::MIN, f32::max);
        let amount = (x.hypot(y) * 1.5 / MOST.ln()).powf(1.0 / 1.5) * 100.0;
        Self {
            hue: y.atan2(x).to_degrees().rem_euclid(360.0).round(),
            amount: amount.round().min(100.0),
            brightness: (most.exp() * 100.0).round().clamp(10.0, 300.0),
        }
    }

    fn spot(&self, color: Rgb) -> Spot {
        let amount = (self.amount / 100.0).clamp(0.0, 1.0).powf(1.5);
        let toward = HUES.map(|h| (self.hue - h).to_radians().cos().max(0.0));
        Spot {
            color: color.to_array(),
            gain: self
                .shares()
                .map(|v| (v * self.brightness / 100.0).max(0.001)),
            add: toward.map(|v| v * amount * ADDED),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Match {
    /// What was set while the lights showed white, the dark grey and `CHECKS`.
    white: Look,
    dark: Look,
    spots: [Look; CHECKS.len()],
    /// The colour depth of the device, which comes before the correction.
    depth: f32,
}

impl Match {
    fn new(depth: f32) -> Self {
        Self {
            white: NEUTRAL,
            dark: NEUTRAL,
            spots: [NEUTRAL; CHECKS.len()],
            depth,
        }
    }

    /// Continues with colours that were matched before.
    fn from(curves: &Curves, depth: f32) -> Self {
        let mut m = Self::new(depth);
        let level = m.level();
        m.white = Look::of(curves.gain);
        m.dark = Look::of(curves.power.map(|p| level.powf(p - 1.0)));
        for (look, spot) in m.spots.iter_mut().zip(curves.spots.iter()) {
            *look = Look::of(spot.gain);
        }
        m
    }

    /// A colour as it comes to the correction.
    fn deep(&self, color: Rgb) -> Rgb {
        let depth = ColorCorrection {
            gamma: self.depth,
            ..ColorCorrection::default()
        };
        depth.apply(color)
    }

    fn level(&self) -> f32 {
        f32::from(self.deep(GREY).r.max(1)) / 255.0
    }

    /// The colour on the lights, and what is set for it.
    fn color(&self, picked: usize) -> (Rgb, Look) {
        match picked {
            0 => (Rgb::WHITE, self.white),
            1 => (GREY, self.dark),
            _ => {
                let i = (picked - 2).min(CHECKS.len() - 1);
                (CHECKS[i], self.spots[i])
            }
        }
    }

    fn set(&mut self, picked: usize, look: Look) {
        match picked {
            0 => self.white = look,
            1 => self.dark = look,
            _ => {
                if let Some(spot) = self.spots.get_mut(picked - 2) {
                    *spot = look;
                }
            }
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
        let white = self.white_sent();
        let level = self.level();
        let more = self.dark.shares().map(|v| v * self.dark.brightness / 100.0);
        let dark = [0, 1, 2].map(|i| white[i] * more[i] * level);
        let mut curves = Curves::through(white, level, dark);
        if self
            .spots
            .iter()
            .any(|s| s.amount > 0.0 || s.brightness != 100.0)
        {
            // The right ones as well: they keep a correction away from themselves.
            let spots = CHECKS.iter().zip(&self.spots);
            let spots: Vec<_> = spots.map(|(c, look)| look.spot(self.deep(*c))).collect();
            curves.spots = Spots::try_from(spots).unwrap_or_default();
        }
        curves
    }

    fn balance(&self) -> Balance {
        Balance {
            curves: Some(self.curves()),
            ..Balance::default()
        }
    }
}

type SaveHeader = Box<dyn Fn(&Ctx, &str, usize, Balance)>;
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
    static HEADER: RefCell<Option<SaveHeader>> = const { RefCell::new(None) };
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    let color = |c: Rgb| slint::Color::from_rgb_u8(c.r, c.g, c.b);
    let colors: Vec<_> = [Rgb::WHITE, GREY]
        .into_iter()
        .chain(CHECKS)
        .map(color)
        .collect();
    g.set_colors(ModelRc::new(VecModel::from(colors)));

    let c = ctx.clone();
    g.on_changed(move |hue, amount, brightness| {
        let look = Look {
            hue,
            amount,
            brightness,
        };
        let picked = c.ui().global::<Matching>().get_picked().max(0) as usize;
        with(|s| s.values.set(picked, look));
        show(&c);
    });
    let c = ctx.clone();
    g.on_pick(move |index| {
        c.ui().global::<Matching>().set_picked(index);
        show(&c);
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
    g.on_copy_names(move |source, _| {
        let names = copy_places(&c, &source).into_iter().map(|p| p.name.into());
        ModelRc::new(VecModel::from(names.collect::<Vec<SharedString>>()))
    });
    let c = ctx.clone();
    g.on_copy(move |source, index| copy(&c, &source, index));
    ctx.on_slice(|ctx, slice, _| {
        if matches!(slice, "devices" | "mainboard_rgb") {
            let ui = ctx.ui();
            let g = ui.global::<Matching>();
            g.set_revision(g.get_revision().wrapping_add(1));
        }
    });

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

/// Opens the dialog, with what `now` holds. `target` names the device or header for `colors.match`.
pub fn start(
    ctx: &Ctx,
    name: &str,
    target: Value,
    now: Balance,
    save: impl Fn(&Ctx, Balance) + 'static,
) {
    let depth = depth(ctx, &target);
    let values = match &now.curves {
        Some(curves) => Match::from(curves, depth),
        None => Match::new(depth),
    };
    SESSION.set(Some(Session {
        target,
        name: name.to_owned(),
        values,
        save: Box::new(save),
    }));
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    g.set_name(name.into());
    g.set_picked(0);
    g.set_open(true);
    show(ctx);
}

/// Matches a whole device; of a motherboard that is what is on no header.
pub fn start_device(ctx: &Ctx, id: &str, name: &str) {
    let device = id.to_owned();
    let now = read(&device_of(ctx, id)["balance"]);
    start(ctx, name, json!({ "id": id }), now, move |ctx, balance| {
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

/// Lets the page with the headers store the balance of one.
pub fn on_header(save: impl Fn(&Ctx, &str, usize, Balance) + 'static) {
    HEADER.set(Some(Box::new(save)));
}

fn usb(device: &Value) -> String {
    let id = |field: &str| device["info"][field].as_u64().unwrap_or(0);
    format!("{:04x}:{:04x}", id("usb_vid"), id("usb_pid"))
}

fn device_of(ctx: &Ctx, id: &str) -> Value {
    let devices = ctx.slice("devices");
    let mut list = devices.as_array().into_iter().flatten();
    let device = list.find(|d| d["info"]["id"] == id);
    device.cloned().unwrap_or(Value::Null)
}

fn depth(ctx: &Ctx, target: &Value) -> f32 {
    let devices = ctx.slice("devices");
    let mut list = devices.as_array().into_iter().flatten();
    let device = list.find(|d| match target["key"].as_str() {
        Some(key) => usb(d) == key,
        None => d["info"]["id"] == target["id"],
    });
    device.and_then(|d| d["gamma"].as_f64()).unwrap_or(1.0) as f32
}

/// A device or header that can be matched.
struct Place {
    /// The id of the device, or the key of the board and the header after a `#`.
    source: String,
    name: String,
    /// The same for two of one product.
    product: String,
    header: bool,
    balance: Balance,
}

fn places(devices: &Value, board: &Value) -> Vec<Place> {
    let mut places = Vec::new();
    for device in devices.as_array().into_iter().flatten() {
        let own = own_lights(device).len();
        let onboard = device["onboard"].is_object();
        let id = device["info"]["id"].as_str().unwrap_or_default();
        let name = device["info"]["name"].as_str().unwrap_or_default();
        let lit = device["leds"].as_u64().unwrap_or(0) > 0;
        if lit && (!onboard || own > 0) {
            let number = |c: char| c.is_ascii_digit() || c.is_whitespace() || c == '#';
            places.push(Place {
                source: id.to_owned(),
                name: if onboard {
                    t("cooling.sourceModel.motherboard")
                } else {
                    name.to_owned()
                },
                product: name.trim_end_matches(number).to_owned(),
                header: false,
                balance: read(&device["balance"]),
            });
        }
        let key = usb(device);
        let headers = board["settings"]["controllers"][&key].as_array();
        for (i, header) in headers.into_iter().flatten().enumerate() {
            if !onboard || header["leds"].as_u64().unwrap_or(0) == 0 {
                continue;
            }
            let title = tf("mainboardRgb.header", &[("n", &(i + 1).to_string())]);
            let own = header["name"].as_str().unwrap_or_default();
            let parts = header["parts"].as_array().into_iter().flatten();
            let parts: Vec<_> = parts.filter_map(|p| p["name"].as_str()).collect();
            places.push(Place {
                source: format!("{key}#{i}"),
                name: if own.is_empty() {
                    title
                } else {
                    format!("{title} · {own}")
                },
                product: parts.join("\n"),
                header: true,
                balance: read(&header["balance"]),
            });
        }
    }
    places
}

/// Where a match can be copied to, the most alike first.
fn others(mut places: Vec<Place>, source: &str) -> Vec<Place> {
    let Some(at) = places.iter().position(|p| p.source == source) else {
        return Vec::new();
    };
    let from = places.remove(at);
    places.sort_by_key(|p| (p.product != from.product, p.header != from.header));
    places
}

fn copy_places(ctx: &Ctx, source: &str) -> Vec<Place> {
    others(
        places(&ctx.slice("devices"), &ctx.slice("mainboard_rgb")),
        source,
    )
}

fn copy(ctx: &Ctx, source: &str, index: i32) {
    let all = places(&ctx.slice("devices"), &ctx.slice("mainboard_rgb"));
    let Some(from) = all.iter().find(|p| p.source == source).map(|p| p.balance) else {
        return;
    };
    let places = others(all, source);
    let Some(to) = places.get(index.max(0) as usize) else {
        return;
    };
    // How bright the other one is set stays as it is.
    let balance = Balance {
        brightness: to.balance.brightness,
        ..from
    };
    match to.source.split_once('#').filter(|_| to.header) {
        Some((key, header)) => HEADER.with_borrow(|save| {
            if let (Some(save), Ok(header)) = (save, header.parse()) {
                save(ctx, key, header, balance);
            }
        }),
        None => {
            // The match was made on top of the depth of the first.
            let target = match source.split_once('#') {
                Some((key, _)) => json!({ "key": key }),
                _ => json!({ "id": source }),
            };
            let params = json!({ "id": to.source, "value": depth(ctx, &target) });
            ctx.act("devices.set_gamma", params, "");
            set_device(ctx, &to.source, balance);
        }
    }
    ctx.toast(&tf("color.match.copied", &[("name", &to.name)]));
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
        let (_, look) = s.values.color(g.get_picked().max(0) as usize);
        g.set_hue(look.hue);
        g.set_amount(look.amount);
        g.set_brightness(look.brightness);
    });
    send(ctx);
}

fn send(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Matching>();
    let params = SESSION.with_borrow(|session| {
        let s = session.as_ref()?;
        let (color, _) = s.values.color(g.get_picked().max(0) as usize);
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
                with(|s| s.values = Match::from(&curves, s.values.depth));
                show(ctx);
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

    /// Moves the sliders until no small move brings the part closer.
    fn by_eye(mut look: Look, off: impl Fn(Look) -> f32) -> Look {
        let mut best = off(look);
        let mut step = 0.25;
        while step > 0.004 {
            let mut moved = false;
            for (x, y, b) in (0..27).map(|i| (i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1)) {
                let (sin, cos) = look.hue.to_radians().sin_cos();
                let x = look.amount / 100.0 * cos + x as f32 * step;
                let y = look.amount / 100.0 * sin + y as f32 * step;
                let next = Look {
                    hue: y.atan2(x).to_degrees().rem_euclid(360.0),
                    amount: x.hypot(y) * 100.0,
                    brightness: (look.brightness * (1.0 + b as f32 * step)).clamp(10.0, 300.0),
                };
                if next.amount <= 100.0 && off(next) < best - 1e-4 {
                    (best, look, moved) = (off(next), next, true);
                }
            }
            if !moved {
                step /= 2.0;
            }
        }
        // The sliders move in whole steps.
        Look {
            hue: look.hue.round(),
            amount: look.amount.round(),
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
            let mut m = Match::new(1.0);
            let off = |m: &Match, color: Rgb| {
                let wanted = good.show(color.scaled(m.others()));
                apart(bad.show(m.balance().apply(color)), wanted)
            };
            m.white = by_eye(m.white, |white| off(&Match { white, ..m }, Rgb::WHITE));
            m.dark = by_eye(m.dark, |dark| off(&Match { dark, ..m }, GREY));
            for color in CHECKS {
                let far = off(&m, color);
                assert!(far < 0.1, "{name} {color:?}: {far} with {m:?}");
            }
        }
    }

    /// LEDs whose red gets stronger the more blue there is.
    #[test]
    fn a_single_colour_that_stays_wrong_can_be_put_right() {
        for depth in [1.0, 1.8] {
            let show = |sent: Rgb| {
                let [r, g, b] = sent.to_array().map(|v| (f32::from(v) / 255.0).powi(2));
                [r * (1.0 + 3.0 * (b - g).max(0.0)), g, b]
            };
            let good = |c: Rgb| c.to_array().map(|v| (f32::from(v) / 255.0).powi(2));
            let mut m = Match::new(depth);
            let off = |m: &Match, color: Rgb| {
                let wanted = m.deep(color);
                apart(show(m.balance().apply(wanted)), good(wanted))
            };
            let purple = CHECKS.iter().position(|c| c.b == 185).unwrap();
            assert!(off(&m, CHECKS[purple]) > 0.3);
            let before = CHECKS.map(|c| off(&m, c));
            m.spots[purple] = by_eye(NEUTRAL, |look| {
                let mut m = m;
                m.spots[purple] = look;
                off(&m, CHECKS[purple])
            });
            assert!(off(&m, CHECKS[purple]) < 0.1, "{m:?}");
            for (i, color) in CHECKS.into_iter().enumerate().filter(|(i, _)| *i != purple) {
                assert!((off(&m, color) - before[i]).abs() < 0.02, "{color:?}");
            }
            // Saved and opened again it is the same.
            let again = Match::from(&m.curves(), depth);
            for color in CHECKS.into_iter().chain([Rgb::WHITE, GREY]) {
                let (a, b) = (m.balance().apply(color), again.balance().apply(color));
                let pairs = a.to_array().into_iter().zip(b.to_array());
                assert!(
                    pairs.into_iter().all(|(a, b)| a.abs_diff(b) <= 3),
                    "{a} {b}"
                );
            }
        }
    }

    #[test]
    fn a_look_comes_back_from_its_factors() {
        for look in [
            NEUTRAL,
            Look {
                hue: 200.0,
                amount: 40.0,
                brightness: 80.0,
            },
            Look {
                hue: 10.0,
                amount: 100.0,
                brightness: 100.0,
            },
        ] {
            let again = Look::of(look.shares().map(|v| v * look.brightness / 100.0));
            assert_eq!(again, look);
        }
    }

    #[test]
    fn a_match_goes_to_the_same_product_first() {
        let device =
            |id: &str, name: &str| json!({ "info": { "id": id, "name": name }, "leds": 8 });
        let mut board = device("hid:0b05:19af", "Board");
        board["info"]["usb_vid"] = json!(0x0b05);
        board["info"]["usb_pid"] = json!(0x19af);
        board["onboard"] = json!({ "leds": [] });
        let list = json!([
            device("k", "Keyboard"),
            device("ram:71", "RAM stick 1"),
            board,
            device("ram:73", "RAM stick 2")
        ]);
        let header =
            |name: &str, leds: u8| json!({ "name": "", "leds": leds, "parts": [{ "name": name }] });
        let headers = json!({ "settings": { "controllers": {
            "0b05:19af": [header("Fan", 12), header("Card", 30), header("", 0), header("Fan", 12)],
        } } });
        let names = |source: &str| -> Vec<String> {
            let found = others(places(&list, &headers), source);
            found.into_iter().map(|p| p.source).collect()
        };
        assert_eq!(names("ram:71")[0], "ram:73");
        assert_eq!(names("ram:71").len(), 5);
        assert_eq!(names("0b05:19af#0")[..2], ["0b05:19af#3", "0b05:19af#1"]);
        assert!(names("gone").is_empty());
    }

    #[test]
    fn untouched_controls_change_nothing() {
        let balance = Match::new(1.0).balance();
        for color in CHECKS {
            assert_eq!(balance.apply(color), color);
        }
        assert!(balance.is_valid());
    }

    #[test]
    fn every_place_of_the_controls_is_valid() {
        for angle in 0..12 {
            for (brightness, amount) in [(10.0, 100.0), (300.0, 100.0), (100.0, 30.0)] {
                let look = Look {
                    hue: angle as f32 * 30.0,
                    amount,
                    brightness,
                };
                let m = Match {
                    white: look,
                    dark: look,
                    spots: [look; CHECKS.len()],
                    depth: 1.8,
                };
                assert!(m.balance().is_valid(), "{look:?}");
                assert_eq!(read(&json!(m.balance())), m.balance());
            }
        }
    }
}
