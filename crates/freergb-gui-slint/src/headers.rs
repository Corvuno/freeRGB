//! Devices → RGB headers: the global switch, and LED count, name, type, colour
//! order, release fallback and canvas rectangle per motherboard header.
//! Ported from the egui client (`mainboard_rgb.rs`); the daemon validates and
//! drives the hardware (docs/MAINBOARD_RGB.md).

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::ui::{ControllerRow, HeaderPart, Headers, RgbHeaderRow};
use freergb_core::Region;
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Driven controller families: (vid, pids, ARGB headers, label).
const FAMILIES: &[(u64, &[u64], usize, &str)] = &[
    (
        0x0b05,
        &[0x18f3, 0x1939, 0x19af, 0x1aa6, 0x1bed],
        4,
        "ASUS Aura",
    ),
    (0x048d, &[0x5702, 0x8297], 2, "Gigabyte RGB Fusion 2"),
    (
        0x048d,
        &[0x5711],
        6,
        "Gigabyte IT5711 (4 external + 2 onboard)",
    ),
    (0x048d, &[0x8950], 2, "Gigabyte RGB Fusion 2"),
    (0x0414, &[0xa100], 2, "Gigabyte RGB Fusion 2"),
    (0x26ce, &[0x01a2, 0x01a6], 3, "ASRock Polychrome"),
];
const ORDERS: [&str; 6] = ["rgb", "rbg", "grb", "gbr", "brg", "bgr"];
const MAX_NAME: usize = 40;
const MIN_SIZE: f64 = 0.01;
const REGION: [&str; 4] = ["x", "y", "w", "h"];

/// Parts to pick from: name, kind and LED count. The counts of the Lian Li and
/// Sapphire parts come from one user's working setup, not from the makers.
const PARTS: &[(&str, &str, u64)] = &[
    ("Arctic P12 A-RGB", "fan", 12),
    ("Arctic Liquid Freezer III", "pump", 12),
    ("Lian Li O11D Evo", "strip", 21),
    ("Sapphire Nitro+ (30)", "card", 30),
    ("Sapphire Nitro+ (4)", "card", 4),
    ("", "fan", 8),
    ("", "fan", 12),
    ("", "fan", 16),
    ("", "fan", 18),
    ("", "strip", 10),
];
/// Field number of the LED count of the first part, see `State::typed`.
const PART_FIELD: usize = 100;

fn part_name(name: &str, kind: &str) -> String {
    match (name, kind) {
        ("", "strip") => t("mainboardRgb.parts.strip"),
        ("", _) => t("mainboardRgb.parts.fan"),
        // The number in brackets only tells two entries of the list apart.
        _ => name.split(" (").next().unwrap_or(name).to_owned(),
    }
}

#[derive(Debug, PartialEq)]
struct Controller {
    key: String,
    label: &'static str,
    headers: usize,
    detected: bool,
}

/// Controllers to show: detected motherboard devices plus saved keys, sorted.
fn controllers(devices: &[Value], saved: &Map<String, Value>) -> Vec<Controller> {
    let mut out: Vec<Controller> = Vec::new();
    let mut add = |key: String, label, headers, detected| {
        if !out.iter().any(|c| c.key == key) {
            out.push(Controller {
                key,
                label,
                headers,
                detected,
            });
        }
    };
    let family = |vid, pid| {
        FAMILIES
            .iter()
            .find(|(v, p, _, _)| *v == vid && p.contains(&pid))
    };
    for device in devices {
        let info = &device["info"];
        let (Some(vid), Some(pid)) = (info["usb_vid"].as_u64(), info["usb_pid"].as_u64()) else {
            continue;
        };
        let key = format!("{vid:04x}:{pid:04x}");
        if info["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("module:msi-motherboard:"))
        {
            add(key, "MSI Mystic Light", 4, true);
        } else if let Some((_, _, headers, label)) = family(vid, pid) {
            add(key, label, *headers, true);
        }
    }
    for key in saved.keys() {
        let mut ids = key.split(':').map(|x| u64::from_str_radix(x, 16).ok());
        let known = match (ids.next(), ids.next()) {
            (Some(Some(vid)), Some(Some(pid))) => family(vid, pid),
            _ => None,
        };
        let (label, headers) = match known {
            Some(f) => (f.3, f.2),
            None if key.starts_with("1462:") || key.starts_with("0db0:") => ("MSI Mystic Light", 4),
            None => ("Controller", 4),
        };
        add(key.clone(), label, headers, false);
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The header object at `index`, padding the list with unused headers.
fn header_mut<'a>(settings: &'a mut Value, key: &str, index: usize) -> &'a mut Map<String, Value> {
    if !settings["controllers"].is_object() {
        settings["controllers"] = json!({});
    }
    let list = &mut settings["controllers"][key];
    if !list.is_array() {
        *list = json!([]);
    }
    let list = list.as_array_mut().expect("array");
    while list.len() <= index {
        list.push(json!({"leds": 0}));
    }
    if !list[index].is_object() {
        list[index] = json!({"leds": 0});
    }
    list[index].as_object_mut().expect("object")
}

/// A 12 V RGB header is one colour slot; ARGB counts stop at the daemon limit.
fn set_leds(settings: &mut Value, key: &str, index: usize, leds: u64, max: u64) {
    let header = header_mut(settings, key, index);
    let max = if header.get("type").is_some_and(|t| t == "rgb") {
        1
    } else {
        max
    };
    header.insert("leds".into(), json!(leds.min(max)));
}

fn set_type(settings: &mut Value, key: &str, index: usize, rgb: bool) {
    let header = header_mut(settings, key, index);
    if rgb {
        header.insert("type".into(), json!("rgb"));
        let leds = header.get("leds").and_then(Value::as_u64).unwrap_or(0);
        header.insert("leds".into(), json!(leds.min(1)));
    } else {
        header.remove("type");
    }
}

fn parts<'a>(settings: &'a Value, key: &str, index: usize) -> &'a [Value] {
    let parts = settings["controllers"][key][index]["parts"].as_array();
    parts.map(Vec::as_slice).unwrap_or_default()
}

fn led_sum(parts: &[Value]) -> u64 {
    parts.iter().filter_map(|p| p["leds"].as_u64()).sum()
}

/// Changes the parts of a header; its LED count follows. Strips get some spare
/// LEDs, so that their count can be tried without opening the board again.
fn edit_parts(
    settings: &mut Value,
    key: &str,
    index: usize,
    max: u64,
    change: impl FnOnce(&mut Vec<Value>),
) {
    let mut list = parts(settings, key, index).to_vec();
    change(&mut list);
    let sum = led_sum(&list);
    if sum > max {
        return;
    }
    let ring = |p: &Value| matches!(p["kind"].as_str(), Some("fan" | "pump"));
    let leds = if list.iter().all(ring) {
        sum
    } else {
        (sum + 20).next_multiple_of(20).min(max)
    };
    let header = header_mut(settings, key, index);
    if list.is_empty() {
        header.remove("parts");
    } else {
        header.remove("type");
        header.insert("parts".into(), Value::Array(list));
    }
    header.insert("leds".into(), json!(leds));
}

/// A free place on the canvas for a new part, else the first one.
fn free_place(settings: &Value, kind: &str) -> Region {
    let (w, h) = match kind {
        "fan" => (0.16, 0.26),
        "pump" => (0.14, 0.23),
        _ => (0.5, 0.06),
    };
    let controllers = settings["controllers"].as_object().into_iter().flatten();
    let taken: Vec<Region> = controllers
        .flat_map(|(_, headers)| headers.as_array().into_iter().flatten())
        .flat_map(|header| header["parts"].as_array().into_iter().flatten())
        .filter_map(|part| serde_json::from_value(part["region"].clone()).ok())
        .collect();
    let at = |x: f32, y: f32| Region { x, y, w, h };
    let free = |r: &Region| {
        taken
            .iter()
            .all(|t| r.x + r.w <= t.x || t.x + t.w <= r.x || r.y + r.h <= t.y || t.y + t.h <= r.y)
    };
    let steps = |size: f32| {
        let count = ((0.98 - size) / 0.02) as usize;
        (0..=count).map(|i| 0.02 + i as f32 * 0.02)
    };
    let mut places = steps(h).flat_map(|y| steps(w).map(move |x| (x, y)));
    places
        .find(|(x, y)| free(&at(*x, *y)))
        .map_or(at(0.02, 0.02), |(x, y)| at(x, y))
}

/// Adds `count` parts of an entry of [`PARTS`] and numbers them on.
fn add_parts(settings: &mut Value, key: &str, index: usize, pick: usize, count: u64, max: u64) {
    let Some((name, kind, leds)) = PARTS.get(pick) else {
        return;
    };
    let name = part_name(name, kind);
    if *kind == "card" {
        // Kept when the header already has a balance of its own.
        header_mut(settings, key, index)
            .entry("balance")
            .or_insert_with(|| {
                let [red, green, blue] = from_tone(CARD_TONE);
                json!({ "red": red, "green": green, "blue": blue })
            });
    }
    for _ in 0..count {
        let controllers = settings["controllers"].as_object().into_iter().flatten();
        let same = controllers
            .flat_map(|(_, headers)| headers.as_array().into_iter().flatten())
            .flat_map(|header| header["parts"].as_array().into_iter().flatten())
            .filter_map(|part| part["name"].as_str()?.strip_prefix(name.as_str()))
            .filter_map(|rest| rest.trim().parse::<u64>().ok())
            .max();
        let next = same.unwrap_or(0) + 1;
        let place = free_place(settings, kind);
        let numbered = *kind == "fan" || *kind == "strip" && name == part_name("", kind);
        let name = if numbered {
            format!("{name} {next}")
        } else {
            name.clone()
        };
        edit_parts(settings, key, index, max, |parts| {
            parts.push(json!({"kind": kind, "name": name, "leds": leds, "region": place}));
        });
    }
}

/// Kept as typed; `cleaned` trims it before saving or comparing.
fn set_name(settings: &mut Value, key: &str, index: usize, name: &str) {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    header_mut(settings, key, index).insert("name".into(), json!(name));
}

/// `rgb` is the default and stays out of the file.
fn set_order(settings: &mut Value, key: &str, index: usize, order: &str) {
    let header = header_mut(settings, key, index);
    if order == "rgb" || !ORDERS.contains(&order) {
        header.remove("order");
    } else {
        header.insert("order".into(), json!(order));
    }
}

/// `spectrum` (default), `off`, or `#rrggbb` for a static colour.
fn set_fallback(settings: &mut Value, key: &str, index: usize, fallback: &str) {
    let header = header_mut(settings, key, index);
    match fallback {
        "off" => header.insert("fallback".into(), json!({"mode": "off"})),
        c if c.starts_with('#') && c.len() == 7 => {
            header.insert("fallback".into(), json!({"mode": "static", "color": c}))
        }
        _ => header.remove("fallback"),
    };
}

fn region(header: &Value) -> [f64; 4] {
    let full = [0.0, 0.0, 1.0, 1.0];
    std::array::from_fn(|i| header["region"][REGION[i]].as_f64().unwrap_or(full[i]))
}

/// x and y stay within 0..1, width and height within 0.01..1.
fn clamp_region(field: usize, value: f64) -> f64 {
    value.clamp(if field >= 2 { MIN_SIZE } else { 0.0 }, 1.0)
}

fn set_region(settings: &mut Value, key: &str, index: usize, field: usize, value: f64) {
    let header = header_mut(settings, key, index);
    let mut next = region(&Value::Object(header.clone()));
    next[field] = clamp_region(field, value);
    header.insert(
        "region".into(),
        json!({"x": next[0], "y": next[1], "w": next[2], "h": next[3]}),
    );
}

/// Headers the board fixes (MSI zones): their LED count and type always win.
fn merged(settings: &Value, fixed: &Value) -> Value {
    let mut out = settings.clone();
    for (key, headers) in fixed.as_object().into_iter().flatten() {
        for (i, fixed) in headers.as_array().into_iter().flatten().enumerate() {
            let header = header_mut(&mut out, key, i);
            header.insert("leds".into(), fixed["leds"].clone());
            if fixed["type"] == "rgb" {
                header.insert("type".into(), json!("rgb"));
            } else {
                header.remove("type");
            }
            if !header.contains_key("name") {
                if let Some(name) = fixed["name"].as_str() {
                    header.insert("name".into(), json!(name));
                }
            }
        }
    }
    out
}

/// The form that is saved: names trimmed, blank ones and unused tail headers
/// dropped.
fn cleaned(settings: &Value) -> Value {
    let mut out = settings.clone();
    let Some(controllers) = out["controllers"].as_object_mut() else {
        return out;
    };
    for list in controllers.values_mut() {
        let Some(list) = list.as_array_mut() else {
            continue;
        };
        for header in list.iter_mut().filter_map(Value::as_object_mut) {
            let name = header
                .get("name")
                .and_then(Value::as_str)
                .map(|n| n.trim().to_owned());
            match name {
                Some(n) if !n.is_empty() => header.insert("name".into(), json!(n)),
                _ => header.remove("name"),
            };
        }
        while list.last().is_some_and(|h| *h == json!({"leds": 0})) {
            list.pop();
        }
    }
    controllers.retain(|_, list| list.as_array().is_none_or(|l| !l.is_empty()));
    out
}

/// Typed LED count; empty counts as 0, anything else is refused.
fn parse_leds(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    text.parse().ok()
}

fn parse_fraction(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

/// What a number field shows: the text being typed while it still means the
/// stored value, else the stored value itself (e.g. after clamping).
fn leds_text(typed: Option<&String>, leds: u64) -> String {
    match typed {
        Some(text) if parse_leds(text) == Some(leds) => text.clone(),
        _ => leds.to_string(),
    }
}

fn fraction_text(typed: Option<&String>, field: usize, value: f64) -> String {
    match typed {
        // "0" or "0." on the way to "0.5" must stay as typed.
        Some(text)
            if text.is_empty()
                || parse_fraction(text)
                    .is_some_and(|v| v <= 1.0 && clamp_region(field, v) == value) =>
        {
            text.clone()
        }
        _ => ((value * 1000.0).round() / 1000.0).to_string(),
    }
}

pub fn hex(color: slint::Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        color.red(),
        color.green(),
        color.blue()
    )
}

fn color(hex: &str) -> slint::Color {
    let channel = |i: usize| {
        hex.get(1 + i * 2..3 + i * 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .unwrap_or(255)
    };
    slint::Color::from_rgb_u8(channel(0), channel(1), channel(2))
}

#[derive(Default)]
struct State {
    /// `None` follows what the daemon has saved.
    draft: Option<Value>,
    /// Number fields as typed, by (controller, header, field); field 0 is LEDs.
    typed: HashMap<(String, usize, usize), String>,
    /// Headers with the expert settings open.
    open: Vec<(String, usize)>,
    /// Headers that show red, green and blue below the hue.
    fine: Vec<(String, usize)>,
    saving: bool,
    /// The balance that was sent last, for which header.
    balanced: Option<(Instant, String, usize, [f32; 4])>,
}

struct Page {
    state: RefCell<State>,
    rows: Rc<VecModel<ControllerRow>>,
}

pub fn init(ctx: &Ctx) {
    let page = Rc::new(Page {
        state: RefCell::default(),
        rows: Rc::default(),
    });
    let ui = ctx.ui();
    let g = ui.global::<Headers>();
    g.set_controllers(page.rows.clone().into());

    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_enabled(move |on| edit(&c, &p, |draft, _| draft["enabled"] = json!(on)));
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_name(move |key, i, name| {
        edit(&c, &p, |draft, _| set_name(draft, &key, i as usize, &name))
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_type(move |key, i, kind| {
        edit(&c, &p, |draft, state| {
            state.typed.remove(&(key.to_string(), i as usize, 0));
            set_type(draft, &key, i as usize, kind == 1);
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_leds(move |key, i, text| {
        let max = max_leds(&c);
        edit(&c, &p, |draft, state| {
            if let Some(leds) = parse_leds(&text) {
                set_leds(draft, &key, i as usize, leds, max);
            }
            state
                .typed
                .insert((key.to_string(), i as usize, 0), text.to_string());
        })
    });
    let names = PARTS.iter().map(|(name, kind, leds)| {
        let name = match *name {
            "" => part_name("", kind),
            name if name.contains('(') => part_name(name, kind),
            name => name.to_owned(),
        };
        SharedString::from(format!("{name} · {leds} LEDs"))
    });
    g.set_catalog(ModelRc::new(VecModel::from(names.collect::<Vec<_>>())));
    let (c, p) = (ctx.clone(), page.clone());
    g.on_add_parts(move |key, i, pick, count| {
        let max = max_leds(&c);
        edit(&c, &p, |draft, _| {
            let count = count.max(1) as u64;
            add_parts(draft, &key, i as usize, pick.max(0) as usize, count, max)
        });
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_remove_part(move |key, i, part| {
        let max = max_leds(&c);
        edit(&c, &p, |draft, state| {
            state.typed.retain(|(_, _, field), _| *field < PART_FIELD);
            edit_parts(draft, &key, i as usize, max, |parts| {
                if (part as usize) < parts.len() {
                    parts.remove(part as usize);
                }
            })
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_move_part(move |key, i, part, by| {
        let max = max_leds(&c);
        edit(&c, &p, |draft, state| {
            state.typed.retain(|(_, _, field), _| *field < PART_FIELD);
            edit_parts(draft, &key, i as usize, max, |parts| {
                let (from, to) = (part as usize, (part + by).max(0) as usize);
                if from < parts.len() && to < parts.len() {
                    parts.swap(from, to);
                }
            })
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_part_leds(move |key, i, part, text| {
        let max = max_leds(&c);
        let part = part as usize;
        edit(&c, &p, |draft, state| {
            if let Some(leds) = parse_leds(&text).filter(|leds| *leds > 0) {
                edit_parts(draft, &key, i as usize, max, |parts| {
                    if let Some(part) = parts.get_mut(part) {
                        part["leds"] = json!(leds);
                    }
                });
            }
            let field = PART_FIELD + part;
            state
                .typed
                .insert((key.to_string(), i as usize, field), text.to_string());
        });
        // Shows at once where the part now ends.
        light_part(&c, &p, &key, i as usize, part);
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_light_part(move |key, i, part| light_part(&c, &p, &key, i as usize, part as usize));
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_order(move |key, i, order| {
        if let Some(order) = ORDERS.get(order as usize) {
            edit(&c, &p, |draft, _| set_order(draft, &key, i as usize, order));
        }
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_balance(move |key, i, channel, percent| {
        set_balance(&c, &p, &key, i as usize, |values| {
            if let Some(value) = values.get_mut(channel as usize) {
                *value = percent;
            }
        });
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_tone(move |key, i, tone| {
        set_balance(&c, &p, &key, i as usize, |values| {
            values[..3].copy_from_slice(&from_tone(tone))
        });
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_toggle_fine(move |key, i| {
        toggle(
            &mut p.state.borrow_mut().fine,
            (key.to_string(), i as usize),
        );
        show(&c, &p);
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_fallback(move |key, i, mode| {
        let value = ["spectrum", "off", "#ffffff"]
            .get(mode as usize)
            .copied()
            .unwrap_or("spectrum");
        edit(&c, &p, |draft, _| {
            set_fallback(draft, &key, i as usize, value)
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_color(move |key, i, value| {
        edit(&c, &p, |draft, _| {
            set_fallback(draft, &key, i as usize, &hex(value))
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_region(move |key, i, field, text| {
        edit(&c, &p, |draft, state| {
            let field = (field as usize).min(3);
            if let Some(value) = parse_fraction(&text) {
                set_region(draft, &key, i as usize, field, value);
            }
            state
                .typed
                .insert((key.to_string(), i as usize, field + 1), text.to_string());
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_toggle_advanced(move |key, i| {
        toggle(
            &mut p.state.borrow_mut().open,
            (key.to_string(), i as usize),
        );
        show(&c, &p);
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_discard(move || {
        {
            let mut state = p.state.borrow_mut();
            state.draft = None;
            state.typed.clear();
        }
        show(&c, &p);
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_save(move || {
        let view = c.slice("mainboard_rgb");
        let settings = {
            let mut state = p.state.borrow_mut();
            let Some(draft) = &state.draft else { return };
            let settings = cleaned(&merged(draft, &view["fixed_headers"]));
            state.saving = true;
            settings
        };
        show(&c, &p);
        let p = p.clone();
        c.call(
            "mainboard_rgb.save",
            json!({ "settings": settings }),
            move |ctx, reply| {
                // The draft stays until the daemon reports it back (see `show`).
                p.state.borrow_mut().saving = false;
                if let Err(error) = reply {
                    ctx.fail(&error);
                }
                show(ctx, &p);
            },
        );
    });
    let c = ctx.clone();
    g.on_test(move |key, i| {
        c.act(
            "mainboard_rgb.test",
            json!({ "key": key.as_str(), "index": i }),
            "",
        );
    });

    ctx.on_slice(move |ctx, slice, _| {
        if matches!(slice, "mainboard_rgb" | "devices") {
            show(ctx, &page);
        }
    });
}

/// Lights a part as it is entered now, if the board already drives its LEDs.
fn light_part(ctx: &Ctx, page: &Page, key: &str, index: usize, part: usize) {
    let view = ctx.slice("mainboard_rgb");
    let state = page.state.borrow();
    let current = state.draft.as_ref().unwrap_or(&view["settings"]);
    let list = parts(current, key, index);
    let Some(leds) = list.get(part).and_then(|p| p["leds"].as_u64()) else {
        return;
    };
    let start = led_sum(&list[..part]);
    if start + leds <= driven(&view, key, index) {
        ctx.act(
            "mainboard_rgb.light",
            json!({ "key": key, "header": index, "start": start, "count": leds }),
            "",
        );
    }
}

/// LEDs of a header as saved in the service.
fn driven(view: &Value, key: &str, index: usize) -> u64 {
    let header = &view["settings"]["controllers"][key][index];
    header["leds"].as_u64().unwrap_or(0)
}

fn max_leds(ctx: &Ctx) -> u64 {
    ctx.slice("mainboard_rgb")["max_leds"]
        .as_u64()
        .unwrap_or(512)
}

fn toggle(list: &mut Vec<(String, usize)>, entry: (String, usize)) {
    match list.iter().position(|e| *e == entry) {
        Some(at) => {
            list.remove(at);
        }
        None => list.push(entry),
    }
}

const BALANCE: [&str; 4] = ["red", "green", "blue", "brightness"];
/// Percent that is left just before either end of the hue slider. Some LEDs
/// show even a little red strongly, so at the end itself nothing is left.
const LEAST: f32 = 0.2;
/// Until then the daemon has told about a moved slider.
const SETTLE: Duration = Duration::from_secs(3);

/// Where one user's Sapphire Nitro+ matched the fans beside it.
const CARD_TONE: f32 = 79.0;

/// Percent of red, green, blue and brightness that the header gets.
fn balance(header: &Value) -> [f32; 4] {
    BALANCE.map(|c| header["balance"][c].as_f64().unwrap_or(100.0) as f32)
}

/// The balance for a place on the hue slider. Equal steps multiply, because
/// that is how the mixture changes to the eye.
fn from_tone(tone: f32) -> [f32; 3] {
    let way = ((tone - 50.0) / 50.0).clamp(-1.0, 1.0);
    let share = 100.0 * (LEAST / 100.0).powf(way.abs());
    let share = if way.abs() < 1.0 {
        (share * 100.0).round() / 100.0
    } else {
        0.0
    };
    if way >= 0.0 {
        [share, share, 100.0]
    } else {
        [100.0, 100.0, share]
    }
}

/// The place on the hue slider that comes closest to a balance.
fn to_tone([red, green, blue, _]: [f32; 4]) -> f32 {
    let warm = (red.max(LEAST) * green.max(LEAST)).sqrt();
    let way = (warm / blue.max(LEAST)).ln() / (LEAST / 100.0).ln();
    50.0 + 50.0 * way.clamp(-1.0, 1.0)
}

/// Goes to the lights at once: the right value is found by looking at them.
/// Other changes that wait for Save stay as they are.
fn set_balance(
    ctx: &Ctx,
    page: &Page,
    key: &str,
    index: usize,
    change: impl FnOnce(&mut [f32; 4]),
) {
    let mut state = page.state.borrow_mut();
    // The daemon's answer may not show the slider that was moved just before.
    let mut values = match &state.balanced {
        Some((at, k, i, values)) if at.elapsed() < SETTLE && k == key && *i == index => *values,
        _ => balance(&ctx.slice("mainboard_rgb")["settings"]["controllers"][key][index]),
    };
    change(&mut values);
    state.balanced = Some((Instant::now(), key.to_owned(), index, values));
    let [red, green, blue, brightness] = values.map(|v| (f64::from(v) * 100.0).round() / 100.0);
    let balance = json!({ "red": red, "green": green, "blue": blue, "brightness": brightness });
    if let Some(draft) = &mut state.draft {
        header_mut(draft, key, index).insert("balance".into(), balance.clone());
    }
    drop(state);
    ctx.act(
        "mainboard_rgb.balance",
        json!({ "key": key, "header": index, "balance": balance }),
        "",
    );
}

/// Applies one change to the draft and redraws.
fn edit(ctx: &Ctx, page: &Page, change: impl FnOnce(&mut Value, &mut State)) {
    let view = ctx.slice("mainboard_rgb");
    if !view["settings"].is_object() {
        return;
    }
    {
        let mut state = page.state.borrow_mut();
        let base = state
            .draft
            .take()
            .unwrap_or_else(|| view["settings"].clone());
        let mut draft = merged(&base, &view["fixed_headers"]);
        change(&mut draft, &mut state);
        state.draft = Some(draft);
    }
    show(ctx, page);
}

fn show(ctx: &Ctx, page: &Page) {
    let ui = ctx.ui();
    let g = ui.global::<Headers>();
    let view = ctx.slice("mainboard_rgb");
    let available = view["settings"].is_object();
    g.set_available(available);
    if !available {
        page.rows.set_vec(Vec::new());
        return;
    }
    let mut state = page.state.borrow_mut();
    let fixed = &view["fixed_headers"];
    let saved = cleaned(&merged(&view["settings"], &Value::Null));
    if state
        .draft
        .as_ref()
        .is_some_and(|d| cleaned(&merged(d, fixed)) == saved)
    {
        state.draft = None;
    }
    let current = merged(state.draft.as_ref().unwrap_or(&view["settings"]), fixed);
    let dirty = cleaned(&current) != saved;
    let vendors: Vec<_> = view["vendor_software"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let enabled = current["enabled"].as_bool().unwrap_or(true);
    g.set_enabled(enabled);
    g.set_dirty(dirty);
    g.set_saving(state.saving);
    g.set_warning(if vendors.is_empty() {
        SharedString::new()
    } else {
        tf(
            "mainboardRgb.vendorRunning",
            &[("names", &vendors.join(", "))],
        )
        .into()
    });
    g.set_error(view["error"].as_str().unwrap_or_default().into());
    let devices = ctx.slice("devices");
    let list = controllers(
        devices.as_array().map(Vec::as_slice).unwrap_or_default(),
        current["controllers"].as_object().unwrap_or(&Map::new()),
    );
    let next: Vec<(ControllerRow, Vec<RgbHeaderRow>)> = if enabled { list } else { Vec::new() }
        .into_iter()
        .map(|c| {
            let fixed = fixed[&c.key].as_array();
            let headers = (0..fixed.map_or(c.headers, Vec::len))
                .map(|i| {
                    let header = &current["controllers"][&c.key][i];
                    let rgb = header["type"] == "rgb";
                    let leds = header["leds"].as_u64().unwrap_or(0);
                    let typed = |field| state.typed.get(&(c.key.clone(), i, field));
                    let region = region(header);
                    let text = |f: usize| fraction_text(typed(f + 1), f, region[f]).into();
                    let report = view["detected"][&c.key]["headers"][i]["present"]
                        .as_bool()
                        .map_or_else(String::new, |present| {
                            t(if present {
                                "mainboardRgb.detected"
                            } else {
                                "mainboardRgb.mainboardRgb.notReportedByController"
                            })
                        });
                    let list = parts(&current, &c.key, i);
                    let mut end = 0;
                    let part_rows: Vec<HeaderPart> = list
                        .iter()
                        .enumerate()
                        .map(|(n, part)| {
                            let leds = part["leds"].as_u64().unwrap_or(0);
                            end += leds;
                            HeaderPart {
                                name: part["name"].as_str().unwrap_or_default().into(),
                                ring: matches!(part["kind"].as_str(), Some("fan" | "pump")),
                                leds: leds_text(typed(PART_FIELD + n), leds).into(),
                                can_light: c.detected
                                    && vendors.is_empty()
                                    && end <= driven(&view, &c.key, i),
                            }
                        })
                        .collect();
                    RgbHeaderRow {
                        used: if leds == 0 {
                            SharedString::new()
                        } else {
                            let used = if list.is_empty() { leds } else { end };
                            format!("{used} LEDs").into()
                        },
                        parts: ModelRc::new(VecModel::from(part_rows)),
                        title: tf("mainboardRgb.header", &[("n", &(i + 1).to_string())]).into(),
                        placeholder: tf(
                            "mainboardRgb.mainboardRgb.argbHeaderValue",
                            &[("p0", &(i + 1).to_string())],
                        )
                        .into(),
                        name: header["name"].as_str().unwrap_or_default().into(),
                        kind: i32::from(rgb),
                        locked: fixed.is_some(),
                        leds: leds_text(typed(0), leds).into(),
                        order: ORDERS
                            .iter()
                            .position(|o| header["order"] == *o)
                            .unwrap_or(0) as i32,
                        red: balance(header)[0],
                        green: balance(header)[1],
                        blue: balance(header)[2],
                        tone: to_tone(balance(header)),
                        brightness: balance(header)[3],
                        fine: state.fine.contains(&(c.key.clone(), i)),
                        has_fallback: c.key.starts_with("0b05:"),
                        fallback: match header["fallback"]["mode"].as_str() {
                            Some("off") => 1,
                            Some("static") => 2,
                            _ => 0,
                        },
                        color: color(header["fallback"]["color"].as_str().unwrap_or("#ffffff")),
                        x: text(0),
                        y: text(1),
                        w: text(2),
                        h: text(3),
                        report: report.into(),
                        open: state.open.contains(&(c.key.clone(), i)),
                        // Testing drives the saved table, so save first.
                        can_test: !dirty && c.detected && leds > 0 && vendors.is_empty(),
                    }
                })
                .collect();
            let row = ControllerRow {
                title: c.label.into(),
                subtitle: format!(
                    "{}{}",
                    c.key,
                    if c.detected {
                        String::new()
                    } else {
                        t("mainboardRgb.mainboardRgb.notDetected")
                    }
                )
                .into(),
                key: c.key.into(),
                headers: ModelRc::default(),
            };
            (row, headers)
        })
        .collect();
    drop(state);
    update(&page.rows, next);
}

/// Changes rows in place, so a field being typed in is not recreated.
fn update(model: &VecModel<ControllerRow>, next: Vec<(ControllerRow, Vec<RgbHeaderRow>)>) {
    let same = model.row_count() == next.len()
        && next.iter().enumerate().all(|(i, (row, headers))| {
            model
                .row_data(i)
                .is_some_and(|o| o.key == row.key && o.headers.row_count() == headers.len())
        });
    if !same {
        model.set_vec(
            next.into_iter()
                .map(|(mut row, headers)| {
                    row.headers = ModelRc::new(VecModel::from(headers));
                    row
                })
                .collect::<Vec<_>>(),
        );
        return;
    }
    for (i, (mut row, headers)) in next.into_iter().enumerate() {
        let Some(old) = model.row_data(i) else {
            continue;
        };
        for (j, mut header) in headers.into_iter().enumerate() {
            if let Some(old) = old.headers.row_data(j) {
                // The same list stays, so that a field in it keeps the cursor.
                if old.parts.row_count() == header.parts.row_count() {
                    for (n, part) in header.parts.iter().enumerate() {
                        if old.parts.row_data(n).as_ref() != Some(&part) {
                            old.parts.set_row_data(n, part);
                        }
                    }
                    header.parts = old.parts.clone();
                }
            }
            if old.headers.row_data(j).as_ref() != Some(&header) {
                old.headers.set_row_data(j, header);
            }
        }
        row.headers = old.headers.clone();
        if row.subtitle != old.subtitle || row.title != old.title {
            model.set_row_data(i, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hue_slider_goes_from_warm_over_neutral_to_blue() {
        assert_eq!(from_tone(0.0), [100.0, 100.0, 0.0]);
        assert_eq!(from_tone(50.0), [100.0; 3]);
        assert_eq!(from_tone(100.0), [0.0, 0.0, 100.0]);
        for tone in [0.0, 12.5, 50.0, 67.5, 100.0] {
            let [red, green, blue] = from_tone(tone);
            let back = to_tone([red, green, blue, 40.0]);
            assert!((back - tone).abs() < 0.5, "{tone}");
        }
        let kit = to_tone(balance(
            &json!({"balance": {"red": 20, "green": 20, "blue": 100}}),
        ));
        assert!((kit - 63.0).abs() < 0.5, "{kit}");
    }

    #[test]
    fn lists_detected_and_saved_controllers() {
        let devices = vec![
            json!({"info": {"usb_vid": 0x0b05, "usb_pid": 0x19af}}),
            json!({"info": {"usb_vid": 0x1b1c, "usb_pid": 0x1bfd}}),
        ];
        let saved = json!({"048d:5702": [{"leds": 16}]});
        let list = controllers(&devices, saved.as_object().unwrap());
        let got: Vec<_> = list
            .iter()
            .map(|c| (c.key.as_str(), c.label, c.headers, c.detected))
            .collect();
        assert_eq!(
            got,
            vec![
                ("048d:5702", "Gigabyte RGB Fusion 2", 2, false),
                ("0b05:19af", "ASUS Aura", 4, true),
            ]
        );
    }

    #[test]
    fn edits_respect_limits_and_drop_defaults() {
        let mut s = json!({"enabled": true, "controllers": {}});
        set_leds(&mut s, "0b05:19af", 2, 700, 512);
        set_name(&mut s, "0b05:19af", 2, "  Front fans ");
        assert_eq!(
            cleaned(&s)["controllers"]["0b05:19af"],
            json!([{"leds": 0}, {"leds": 0}, {"leds": 512, "name": "Front fans"}])
        );
        set_name(&mut s, "0b05:19af", 2, &"x".repeat(60));
        assert_eq!(
            s["controllers"]["0b05:19af"][2]["name"]
                .as_str()
                .unwrap()
                .len(),
            MAX_NAME
        );
        set_order(&mut s, "0b05:19af", 2, "grb");
        set_fallback(&mut s, "0b05:19af", 2, "#ff8800");
        set_type(&mut s, "0b05:19af", 2, true);
        assert_eq!(s["controllers"]["0b05:19af"][2]["leds"], 1);
        set_leds(&mut s, "0b05:19af", 2, 30, 512);
        assert_eq!(s["controllers"]["0b05:19af"][2]["leds"], 1);
        set_type(&mut s, "0b05:19af", 2, false);
        set_order(&mut s, "0b05:19af", 2, "rgb");
        set_fallback(&mut s, "0b05:19af", 2, "spectrum");
        set_name(&mut s, "0b05:19af", 2, " ");
        set_leds(&mut s, "0b05:19af", 2, 0, 512);
        assert_eq!(cleaned(&s)["controllers"], json!({}));
    }

    #[test]
    fn five_fans_are_added_at_five_places() {
        let key = "0b05:19af";
        let mut s = json!({});
        add_parts(&mut s, key, 2, 0, 5, 512);
        let header = &s["controllers"][key][2];
        assert_eq!(header["leds"], 60);
        let list = parts(&s, key, 2);
        assert_eq!(list[4]["name"], "Arctic P12 A-RGB 5");
        let places: Vec<Region> = list
            .iter()
            .map(|p| serde_json::from_value(p["region"].clone()).unwrap())
            .collect();
        for (i, a) in places.iter().enumerate() {
            assert!(a.is_valid() && a.x + a.w <= 1.0 && a.y + a.h <= 1.0);
            for b in &places[i + 1..] {
                assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y);
            }
        }
        // Another header counts on, and a strip leaves room to try its length.
        add_parts(&mut s, key, 0, 0, 1, 512);
        add_parts(&mut s, key, 0, 2, 1, 512);
        assert_eq!(parts(&s, key, 0)[0]["name"], "Arctic P12 A-RGB 6");
        assert_eq!(parts(&s, key, 0)[1]["name"], "Lian Li O11D Evo");
        assert_eq!(s["controllers"][key][0]["leds"], 60);
        // Too many LEDs change nothing.
        edit_parts(&mut s, key, 0, 512, |p| p[1]["leds"] = json!(600));
        assert_eq!(parts(&s, key, 0)[1]["leds"], 21);
        for _ in 0..2 {
            edit_parts(&mut s, key, 0, 512, |p| {
                p.remove(0);
            });
        }
        assert_eq!(cleaned(&s)["controllers"][key][0], json!({"leds": 0}));
    }

    #[test]
    fn canvas_values_are_clamped() {
        let mut s = json!({});
        set_region(&mut s, "0b05:19af", 0, 2, 0.0);
        set_region(&mut s, "0b05:19af", 0, 0, 7.0);
        assert_eq!(
            s["controllers"]["0b05:19af"][0]["region"],
            json!({"x": 1.0, "y": 0.0, "w": 0.01, "h": 1.0})
        );
    }

    #[test]
    fn fixed_headers_override_count_and_type() {
        let fixed = json!({"1462:7c56": [{"name": "JRGB1", "leds": 1, "type": "rgb"}]});
        let s = json!({"controllers": {"1462:7c56": [{"leds": 9, "order": "grb"}]}});
        assert_eq!(
            merged(&s, &fixed)["controllers"]["1462:7c56"][0],
            json!({"leds": 1, "type": "rgb", "order": "grb", "name": "JRGB1"})
        );
    }

    #[test]
    fn number_fields_keep_what_is_being_typed() {
        assert_eq!(leds_text(Some(&String::new()), 0), "");
        assert_eq!(leds_text(Some(&"700".into()), 512), "512");
        assert_eq!(leds_text(None, 8), "8");
        assert_eq!(parse_leds("-1"), None);
        assert_eq!(fraction_text(Some(&"0".into()), 2, 0.01), "0");
        assert_eq!(fraction_text(Some(&"0,5".into()), 2, 0.5), "0,5");
        assert_eq!(fraction_text(Some(&"3".into()), 0, 1.0), "1");
    }
}
