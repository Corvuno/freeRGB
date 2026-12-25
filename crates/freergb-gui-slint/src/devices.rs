//! Devices page: status and brightness per device, setup of new hardware and
//! the placement of devices on the effect canvas.

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::lighting::{sources, STAGE_ASPECT};
use crate::scene;
use crate::ui::{DeviceRow, Devices, SensorRow, SetupRow, Tone, Turn};
use freergb_core::{Orientation, Region};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const EDIT_GRACE: Duration = Duration::from_millis(1500);
const MIN_SIZE: f32 = 0.05;

pub fn init(ctx: &Ctx) {
    let rows: Rc<VecModel<DeviceRow>> = Rc::default();
    let edited: Rc<Cell<Option<Instant>>> = Rc::default();
    let ui = ctx.ui();
    let g = ui.global::<Devices>();
    g.set_rows(rows.clone().into());

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_set_brightness(move |id, value| {
        at.set(Some(Instant::now()));
        // Update the row too, so later refreshes start from the new value.
        if let Some(i) =
            (0..model.row_count()).find(|i| model.row_data(*i).is_some_and(|r| r.id == id))
        {
            if let Some(mut row) = model.row_data(i) {
                row.brightness = value;
                model.set_row_data(i, row);
            }
        }
        c.act(
            "devices.set_brightness",
            json!({ "id": id.as_str(), "value": value }),
            "",
        );
    });

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_set_region(move |index, x, y, w, h, commit| {
        let Some(mut row) = model.row_data(index as usize) else {
            return;
        };
        at.set(Some(Instant::now()));
        let r = fit(x, y, w, h);
        (row.x, row.y, row.w, row.h) = (r.x, r.y, r.w, r.h);
        let id = row.id.to_string();
        model.set_row_data(index as usize, row);
        if commit {
            stack_labels(&model);
            c.act(
                "devices.set_region",
                json!({ "id": id, "x": r.x, "y": r.y, "w": r.w, "h": r.h }),
                "",
            );
        }
    });

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_arrange(move || {
        at.set(Some(Instant::now()));
        for (id, r) in arranged(&c.slice("devices")) {
            let row = model.iter().position(|row| row.id == id);
            let Some((i, mut row)) = row.and_then(|i| Some((i, model.row_data(i)?))) else {
                continue;
            };
            (row.x, row.y, row.w, row.h) = (r.x, r.y, r.w, r.h);
            model.set_row_data(i, row);
            c.act(
                "devices.set_region",
                json!({ "id": id, "x": r.x, "y": r.y, "w": r.w, "h": r.h }),
                "",
            );
        }
        stack_labels(&model);
    });

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_turn(move |index, turn| {
        let Some(mut row) = model.row_data(index as usize) else {
            return;
        };
        at.set(Some(Instant::now()));
        turned(&mut row, turn);
        c.act(
            "devices.set_orientation",
            json!({
                "id": row.id.as_str(), "rotation": row.rotation,
                "flip_x": row.flip_x, "flip_y": row.flip_y,
            }),
            "",
        );
        model.set_row_data(index as usize, row);
    });

    let c = ctx.clone();
    g.on_save_layout(move |name| {
        let name = name.trim();
        if !name.is_empty() {
            let done = tf("layout.savedAs", &[("name", name)]);
            c.act("layouts.save", json!({ "name": name }), done);
        }
    });
    let (c, at) = (ctx.clone(), edited.clone());
    g.on_load_layout(move |name| {
        // The loaded placement replaces what was just dragged.
        at.set(None);
        let done = tf("layout.loaded", &[("name", &name)]);
        c.act("layouts.load", json!({ "name": name.as_str() }), done);
    });
    let c = ctx.clone();
    g.on_delete_layout(move |name| c.act("layouts.delete", json!({ "name": name.as_str() }), ""));

    let c = ctx.clone();
    g.on_light_test(move |id| {
        let params = json!({ "devices": [id.as_str()] });
        c.call("modules.light_test", params, |ctx, reply| match reply {
            Ok(_) | Err(CallError::Superseded) => {}
            // The service refuses only devices that are gone.
            Err(CallError::Rpc { .. }) => ctx.toast_error(&t("devices.testFailed")),
            Err(error) => ctx.fail(&error),
        });
    });
    let setup = |method: &'static str| {
        let c = ctx.clone();
        move |key: slint::SharedString| c.act(method, json!({ "keys": [key.as_str()] }), "")
    };
    g.on_setup_start(setup("modules.setup.start"));
    g.on_setup_retry(setup("modules.setup.retry"));
    g.on_setup_forget(setup("modules.forget"));

    ctx.on_slice(move |ctx, slice, value| match slice {
        "devices" => {
            let busy = edited.get().is_some_and(|at| at.elapsed() < EDIT_GRACE);
            show(&rows, value, busy);
            show_untested(ctx);
        }
        "layouts" => {
            let names: Vec<SharedString> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| Some(n.as_str()?.into()))
                .collect();
            let ui = ctx.ui();
            let g = ui.global::<Devices>();
            // Null without storage (`--no-state`).
            g.set_can_save_layouts(value.is_array());
            g.set_layouts(ModelRc::new(VecModel::from(names)));
        }
        "modules_setup" => show_setup(ctx, value),
        _ => {}
    });
}

/// Keeps a dragged rectangle inside the canvas and at a usable size.
fn fit(x: f32, y: f32, w: f32, h: f32) -> Region {
    let (w, h) = (w.clamp(MIN_SIZE, 1.0), h.clamp(MIN_SIZE, 1.0));
    Region {
        x: x.clamp(0.0, 1.0 - w),
        y: y.clamp(0.0, 1.0 - h),
        w,
        h,
    }
}

/// Places every device where the lighting preview draws it, so an effect runs
/// over them the way the picture shows.
fn arranged(devices: &Value) -> Vec<(String, Region)> {
    let scene = scene::arrange(&sources(devices), STAGE_ASPECT);
    let place = |d: scene::Device| {
        let (w, h) = (scene.w, scene.h);
        (d.id, fit(d.x / w, d.y / h, d.w / w, d.h / h))
    };
    scene.devices.into_iter().map(place).collect()
}

/// Names of devices that start at the same spot are listed below each other.
fn stack_labels(model: &VecModel<DeviceRow>) {
    let mut placed: Vec<(f32, f32)> = Vec::new();
    for (i, mut row) in model.iter().enumerate() {
        let near = |p: &&(f32, f32)| (p.0 - row.x).abs() < 0.12 && (p.1 - row.y).abs() < 0.05;
        let slot = placed.iter().filter(near).count() as i32;
        placed.push((row.x, row.y));
        if row.slot != slot {
            row.slot = slot;
            model.set_row_data(i, row);
        }
    }
}

/// Turns or mirrors a device as seen on the canvas. The service mirrors before
/// it rotates, so on a device lying on its side the two directions swap.
fn turned(row: &mut DeviceRow, turn: Turn) {
    let sideways = row.rotation % 180 != 0;
    match turn {
        Turn::Clockwise => row.rotation = (row.rotation + 90) % 360,
        Turn::MirrorX if !sideways => row.flip_x = !row.flip_x,
        Turn::MirrorY if sideways => row.flip_x = !row.flip_x,
        Turn::MirrorX | Turn::MirrorY => row.flip_y = !row.flip_y,
    }
}

/// Opens a prefilled issue; the user sends it. No serial number or device id.
pub fn report_url(name: &str, usb: Option<(u64, u64)>) -> String {
    let usb = usb.map_or_else(String::new, |(vid, pid)| {
        format!("USB: {vid:04x}:{pid:04x}\n")
    });
    let body = format!(
        "Device: {name}\n{usb}freeRGB: {} ({})\n\nWhat happens:\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    );
    let encode = |text: &str| -> String {
        text.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!(
        "https://github.com/leotrax3d/freeRGB/issues/new?labels=hardware-report&title={}&body={}",
        encode(&format!("Hardware report: {name}")),
        encode(&body),
    )
}

fn row(device: &Value) -> DeviceRow {
    let info = &device["info"];
    let text = |key: &str| info[key].as_str().unwrap_or_default();
    let kind = info["kind"].as_str().unwrap_or("Other");
    let (status, tone, fault) = match &device["status"] {
        Value::String(s) if s == "Connected" => ("devices.status.connected", Tone::Success, None),
        Value::Object(o) => (
            "devices.status.faulted",
            Tone::Danger,
            o.values().next().and_then(Value::as_str),
        ),
        _ => ("devices.status.disconnected", Tone::Neutral, None),
    };
    let region: Region = serde_json::from_value(device["region"].clone()).unwrap_or(Region::FULL);
    let orientation: Orientation =
        serde_json::from_value(device["orientation"].clone()).unwrap_or_default();
    let sensors: Vec<SensorRow> = device["sensors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| SensorRow {
            name: s["name"].as_str().unwrap_or_default().into(),
            unit: crate::sensors::unit(s["unit"].as_str().unwrap_or_default()).into(),
            value: s["value"]
                .as_f64()
                .map_or_else(
                    || "–".to_owned(),
                    |v| crate::sensors::with_unit(v, s["unit"].as_str().unwrap_or_default()),
                )
                .into(),
        })
        .collect();
    let leds = device["leds"].as_u64().unwrap_or(0).to_string();
    let id = info["id"].as_str().unwrap_or_default();
    DeviceRow {
        id: id.into(),
        network: id.starts_with("net:"),
        name: info["name"].as_str().unwrap_or_default().into(),
        detail: tf(
            "layout.leds",
            &[
                ("n", &leds),
                ("vendor", info["vendor"].as_str().unwrap_or_default()),
            ],
        )
        .into(),
        slot: 0,
        lit: device["leds"].as_u64().unwrap_or(0) > 0,
        kind: scene::icon_kind(kind, text("name"), text("vendor")).into(),
        status: t(status).into(),
        tone,
        fault: fault
            .or(device["last_error"].as_str())
            .unwrap_or_default()
            .into(),
        brightness: device["brightness"].as_f64().unwrap_or(1.0) as f32,
        sensors: ModelRc::new(VecModel::from(sensors)),
        x: region.x,
        y: region.y,
        w: region.w,
        h: region.h,
        rotation: device["orientation"]["rotation"].as_i64().unwrap_or(0) as i32,
        flip_x: orientation.flip_x,
        flip_y: orientation.flip_y,
        report: if device["hardware_verified"] == false {
            let ids = info["usb_vid"].as_u64().zip(info["usb_pid"].as_u64());
            // The name of a network strip is the user's own text.
            let name = if id.starts_with("net:") {
                "vendor"
            } else {
                "name"
            };
            report_url(info[name].as_str().unwrap_or_default(), ids).into()
        } else {
            SharedString::default()
        },
    }
}

fn show(model: &VecModel<DeviceRow>, devices: &Value, busy: bool) {
    let list = devices.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut next: Vec<_> = list.iter().map(row).collect();
    let same_ids = model.row_count() == next.len()
        && next
            .iter()
            .enumerate()
            .all(|(i, n)| model.row_data(i).is_some_and(|o| o.id == n.id));
    if !same_ids {
        model.set_vec(next);
        stack_labels(model);
        return;
    }
    for (i, new) in next.iter_mut().enumerate() {
        let Some(old) = model.row_data(i) else {
            continue;
        };
        new.slot = old.slot;
        if busy {
            // Do not pull a slider or rectangle back while the user moves it.
            new.brightness = old.brightness;
            (new.x, new.y, new.w, new.h) = (old.x, old.y, old.w, old.h);
            (new.rotation, new.flip_x, new.flip_y) = (old.rotation, old.flip_x, old.flip_y);
        }
        if (
            &new.name,
            &new.detail,
            &new.status,
            &new.fault,
            new.brightness,
            new.x,
            new.y,
            new.w,
            new.h,
        ) != (
            &old.name,
            &old.detail,
            &old.status,
            &old.fault,
            old.brightness,
            old.x,
            old.y,
            old.w,
            old.h,
        ) || (new.rotation, new.flip_x, new.flip_y) != (old.rotation, old.flip_x, old.flip_y)
            || !new.sensors.iter().eq(old.sensors.iter())
        {
            model.set_row_data(i, new.clone());
        }
    }
    if !busy {
        stack_labels(model);
    }
}

/// The ids in a setup key such as `usb:1532:00a3:if0:0001:0002`.
fn usb_ids(key: &str) -> Option<(u64, u64)> {
    let mut parts = key.strip_prefix("usb:")?.split(':');
    let mut next = || u64::from_str_radix(parts.next()?, 16).ok();
    Some((next()?, next()?))
}

pub fn setup_row(card: &Value) -> Option<SetupRow> {
    let text = |key: &str| card[key].as_str().unwrap_or_default();
    let phase = text("phase");
    let is = |key: &str| card[key] == true;
    let supported = !card["module"].is_null() && !is("builtin");
    // Built-in devices and finished ones already appear as device cards.
    if is("dismissed") || is("builtin") || phase == "ready" && !is("configured") {
        return None;
    }
    let tone = match phase {
        "ready" => Tone::Success,
        "failed" => Tone::Danger,
        "downloading" | "verifying" | "installing" | "initializing" => Tone::Warning,
        _ => Tone::Neutral,
    };
    let hint = match phase {
        "failed" => {
            let kind = card["error"]["code"].as_str().unwrap_or("other");
            let key = format!("setup.err.{kind}");
            let known = t(&key);
            if known == key {
                t("setup.err.other")
            } else {
                known
            }
        }
        "detected" if is("installed") => t("setup.card.installed"),
        "detected" => card["download_size"]
            .as_u64()
            .map_or_else(String::new, |size| {
                tf(
                    "setup.card.needs",
                    &[("size", &format!("{:.1} MB", size as f64 / 1e6))],
                )
            }),
        // The state says it all.
        _ => String::new(),
    };
    let (name, vendor) = (text("name"), text("vendor"));
    let named = name.to_lowercase().starts_with(&vendor.to_lowercase());
    let total = card["progress"]["total"].as_f64().unwrap_or(0.0);
    let progress = if phase == "downloading" && total > 0.0 {
        (card["progress"]["done"].as_f64().unwrap_or(0.0) / total) as f32
    } else {
        -1.0
    };
    Some(SetupRow {
        key: text("key").into(),
        name: name.into(),
        vendor: if named { "" } else { vendor }.into(),
        kind: scene::icon_kind(text("kind"), name, vendor).into(),
        phase: t(&format!("setup.phase.{phase}")).into(),
        tone,
        hint: hint.into(),
        progress,
        can_start: supported && phase == "detected",
        can_retry: supported && phase == "failed",
        can_forget: is("configured"),
        // A device that is ready has its own card, which carries the note.
        report: if supported && phase != "ready" && card["hardware_verified"] == false {
            report_url(name, usb_ids(text("key"))).into()
        } else {
            SharedString::default()
        },
    })
}

fn show_setup(ctx: &Ctx, status: &Value) {
    let rows: Vec<_> = status["cards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(setup_row)
        .collect();
    ctx.ui()
        .global::<Devices>()
        .set_setup(ModelRc::new(VecModel::from(rows)));
    show_untested(ctx);
}

/// The note on untested hardware appears once, below the lists.
fn show_untested(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Devices>();
    let untested = g.get_rows().iter().any(|row| !row.report.is_empty())
        || g.get_setup().iter().any(|row| !row.report.is_empty());
    g.set_untested(untested);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_stay_on_the_canvas() {
        for (x, y, w, h) in [
            (-1.0, 2.0, 0.3, 0.3),
            (0.9, 0.9, 0.5, 0.5),
            (0.0, 0.0, 3.0, 0.0),
        ] {
            let r = fit(x, y, w, h);
            assert!(r.is_valid(), "{r:?}");
            assert!(r.x + r.w <= 1.0001 && r.y + r.h <= 1.0001, "{r:?}");
        }
    }

    #[test]
    fn arranging_gives_every_device_its_own_place() {
        let device = |id: &str, kind: &str, leds: u32| {
            json!({
                "info": {"id": id, "name": id, "kind": kind}, "leds": leds, "status": "Connected",
            })
        };
        let places = arranged(&json!([
            device("k", "Keyboard", 104),
            device("m", "Mouse", 2),
            device("s", "LightingController", 42),
        ]));
        assert_eq!(places.len(), 3);
        for (i, (id, a)) in places.iter().enumerate() {
            assert!(a.is_valid(), "{id} {a:?}");
            for (other, b) in &places[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{id} {a:?} covers {other} {b:?}");
            }
        }
    }

    #[test]
    fn names_at_the_same_spot_are_listed_below_each_other() {
        let at = |x| DeviceRow {
            x,
            ..DeviceRow::default()
        };
        let model = VecModel::from(vec![at(0.0), at(0.0), at(0.5), at(0.0)]);
        stack_labels(&model);
        let slots: Vec<_> = model.iter().map(|row| row.slot).collect();
        assert_eq!(slots, [0, 1, 0, 2]);
    }

    #[test]
    fn turns_match_what_the_canvas_shows() {
        let place = |row: &DeviceRow, x, y| {
            let o: Orientation = serde_json::from_value(json!({
                "rotation": row.rotation, "flip_x": row.flip_x, "flip_y": row.flip_y,
            }))
            .unwrap();
            o.apply(x, y)
        };
        let near = |a: (f32, f32), b: (f32, f32)| {
            assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-5, "{a:?} {b:?}");
        };
        let (px, py) = (0.2, 0.3);
        for start in 0..16 {
            let row = DeviceRow {
                rotation: start / 4 * 90,
                flip_x: start & 1 != 0,
                flip_y: start & 2 != 0,
                ..DeviceRow::default()
            };
            let (x, y) = place(&row, px, py);
            for (turn, expected) in [
                (Turn::Clockwise, (1.0 - y, x)),
                (Turn::MirrorX, (1.0 - x, y)),
                (Turn::MirrorY, (x, 1.0 - y)),
            ] {
                let mut next = row.clone();
                turned(&mut next, turn);
                near(place(&next, px, py), expected);
            }
        }
    }

    #[test]
    fn only_untested_devices_offer_a_report_without_the_serial_number() {
        let device = |verified: Value| {
            row(&json!({
                "info": {"id": "hid:1532:00a3:SERIAL", "name": "Cobra & Co", "serial": "SERIAL",
                    "usb_vid": 0x1532, "usb_pid": 0xa3},
                "hardware_verified": verified,
            }))
            .report
        };
        assert_eq!(device(json!(true)), "");
        assert_eq!(device(Value::Null), "");
        let url = device(json!(false));
        assert!(url.contains("Cobra%20%26%20Co") && url.contains("1532%3A00a3"));
        assert!(!url.contains("SERIAL"));
        assert_eq!(usb_ids("usb:1532:00a3:if0:0001:0002"), Some((0x1532, 0xa3)));
    }

    #[test]
    fn faults_are_shown_with_their_message() {
        let row = row(&json!({
            "info": {"id": "a", "name": "A", "vendor": "V", "kind": "Mouse"},
            "status": {"Faulted": "no answer"}, "leds": 2, "brightness": 0.5,
        }));
        assert_eq!(row.fault, "no answer");
        assert_eq!(row.tone, Tone::Danger);
        assert_eq!((row.x, row.w), (0.0, 1.0));
    }

    #[test]
    fn only_supported_cards_can_be_set_up() {
        let card = |module: Value, phase: &str| {
            setup_row(&json!({"key": "k", "name": "n", "phase": phase, "module": module})).unwrap()
        };
        assert!(card(json!("razer-chroma"), "detected").can_start);
        assert!(!card(Value::Null, "unsupported").can_start);
        assert!(card(json!("razer-chroma"), "failed").can_retry);
    }

    #[test]
    fn module_rows_say_only_what_is_not_obvious() {
        let row = |name: &str, vendor: &str, phase: &str| {
            setup_row(&json!({
                "key": "usb:054c:05c4:if0", "name": name, "vendor": vendor, "kind": "Other",
                "phase": phase, "module": "m", "configured": true, "hardware_verified": false,
            }))
            .unwrap()
        };
        let ready = row("Sony DualShock 4", "Sony", "ready");
        assert_eq!((ready.vendor.as_str(), ready.hint.as_str()), ("", ""));
        assert_eq!(ready.kind, "Gamepad");
        // Its device card carries the note on untested hardware.
        assert_eq!(ready.report, "");
        let waiting = row("Void Elite", "Corsair", "waiting");
        assert_eq!(waiting.vendor, "Corsair");
        assert_ne!(waiting.report, "");
    }
}
