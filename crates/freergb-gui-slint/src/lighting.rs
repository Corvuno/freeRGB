//! Lighting page: live stage, effect tiles, inspector and the layer editor.

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::scene;
use crate::ui::{EffectTile, Field, LayerRow, Lighting, Shape, StageDevice};
use freergb_core::{AudioFeatures, Canvas, Region, Rgb};
use freergb_effects::layers::{BlendMode, Layer};
use freergb_effects::{Effect, EffectContext, EffectSpec};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Local edits win over polled values for this long.
const EDIT_GRACE: Duration = Duration::from_millis(1500);
const FRAME: Duration = Duration::from_millis(50);
const STAGE_ASPECT: f32 = 2.5;

struct Tile {
    name: &'static str,
    effect: Box<dyn Effect>,
}

struct State {
    spec: EffectSpec,
    effect: Box<dyn Effect>,
    started: Instant,
    canvas: Canvas,
    edited: Option<Instant>,
    brightness_edited: Option<Instant>,
    layer: usize,
    sources: Vec<scene::Source>,
    scene: scene::Scene,
    colors: Vec<Rc<VecModel<slint::Color>>>,
    tiles: Vec<Tile>,
    tile_model: Rc<VecModel<EffectTile>>,
    hovered: String,
    fields: Rc<VecModel<Field>>,
    context: EffectContext,
    audio: Arc<Mutex<AudioFeatures>>,
}

type Shared = Rc<RefCell<State>>;

fn color(c: Rgb) -> slint::Color {
    let [r, g, b] = c.to_array();
    slint::Color::from_rgb_u8(r, g, b)
}

fn label(name: &str) -> String {
    t(&format!("effect.{name}"))
}

fn recent(at: Option<Instant>) -> bool {
    at.is_some_and(|at| at.elapsed() < EDIT_GRACE)
}

pub fn init(ctx: &Ctx) {
    let audio = Arc::new(Mutex::new(AudioFeatures::default()));
    let context = EffectContext {
        audio: Some(audio.clone()),
        ..EffectContext::default()
    };
    let spec = EffectSpec::default_for("rainbow_wave").expect("known effect");
    let tiles = EffectSpec::NAMES
        .iter()
        .filter_map(|name| {
            Some(Tile {
                name,
                effect: EffectSpec::default_for(name)?.build_with(&context),
            })
        })
        .collect();
    let state: Shared = Rc::new(RefCell::new(State {
        effect: spec.build_with(&context),
        spec,
        started: Instant::now(),
        canvas: Canvas::new(128, 48),
        edited: None,
        brightness_edited: None,
        layer: 0,
        sources: Vec::new(),
        scene: scene::Scene::default(),
        colors: Vec::new(),
        tiles,
        tile_model: Rc::default(),
        hovered: String::new(),
        fields: Rc::default(),
        context,
        audio,
    }));

    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    g.set_effects(state.borrow().tile_model.clone().into());
    g.set_fields(state.borrow().fields.clone().into());
    g.set_glow_margin(scene::REACH);
    show_tiles(&mut state.borrow_mut());
    show_spec(ctx, &state);

    macro_rules! handler {
        (|$ctx:ident, $state:ident $(, $arg:ident)*| $body:expr) => {{
            let ($ctx, $state) = (ctx.clone(), state.clone());
            move |$($arg),*| { let ($ctx, $state) = (&$ctx, &$state); $body }
        }};
    }

    g.on_select_effect(handler!(|ctx, state, name| {
        if state.borrow().spec.name() != name.as_str() {
            if let Some(spec) = EffectSpec::default_for(&name) {
                state.borrow_mut().layer = 0;
                edit(ctx, state, |s| *s = spec);
            }
        }
    }));
    g.on_select_installed(handler!(|ctx, state, id| {
        let status = ctx.slice("marketplace");
        if let Some(spec) = installed_spec(&status, &id) {
            edit(ctx, state, |s| *s = spec);
        }
    }));
    g.on_set_number(handler!(|ctx, state, key, value| {
        edit_field(ctx, state, &key, json!(value));
    }));
    g.on_set_color(handler!(|ctx, state, key, c| {
        let rgb = Rgb::new(c.red(), c.green(), c.blue());
        edit_field(ctx, state, &key, json!(rgb));
    }));
    g.on_set_brightness(handler!(|ctx, state, value| {
        state.borrow_mut().brightness_edited = Some(Instant::now());
        ctx.act("brightness.set", json!({ "value": value }), "");
    }));
    let c = ctx.clone();
    g.on_set_on(move |on| ctx_pause(&c, !on));
    let s = state.clone();
    g.on_hovered(move |name| s.borrow_mut().hovered = name.into());

    let c = ctx.clone();
    g.on_apply_saved(move |name| {
        c.call(
            "custom_effects.get",
            json!({ "name": name.as_str() }),
            |ctx, reply| match reply {
                Ok(spec) => ctx.act("effects.set", spec, ""),
                Err(error) => ctx.fail(&error),
            },
        );
    });
    let c = ctx.clone();
    g.on_delete_saved(move |name| {
        let done = tf("lighting.custom.deleted", &[("name", &name)]);
        c.act(
            "custom_effects.delete",
            json!({ "name": name.as_str() }),
            done,
        );
    });
    g.on_save_as(handler!(|ctx, state, name| {
        let name = name.trim().to_owned();
        if !name.is_empty() {
            let done = tf("lighting.custom.saved", &[("name", &name)]);
            let params = json!({ "name": name, "effect": state.borrow().spec });
            ctx.act("custom_effects.save", params, done);
        }
    }));

    g.on_layer_select(handler!(|ctx, state, i| {
        state.borrow_mut().layer = i as usize;
        show_spec(ctx, state);
    }));
    g.on_layer_add(handler!(|ctx, state| {
        let mut added = 0;
        edit(ctx, state, |spec| {
            if let EffectSpec::Layers { layers } = spec {
                let mut layer = Layer::new(EffectSpec::default_for("solid").expect("known effect"));
                layer.blend = BlendMode::Add;
                layer.opacity = 0.5;
                layers.push(layer);
                added = layers.len() - 1;
            }
        });
        state.borrow_mut().layer = added;
        show_spec(ctx, state);
    }));
    g.on_layer_remove(handler!(|ctx, state, i| {
        edit(ctx, state, |spec| {
            if let EffectSpec::Layers { layers } = spec {
                if layers.len() > 1 && (i as usize) < layers.len() {
                    layers.remove(i as usize);
                }
            }
        });
    }));
    g.on_layer_move(handler!(|ctx, state, i, by| {
        let target = (i + by).max(0) as usize;
        edit(ctx, state, |spec| {
            if let EffectSpec::Layers { layers } = spec {
                if target < layers.len() && (i as usize) < layers.len() {
                    layers.swap(i as usize, target);
                }
            }
        });
        state.borrow_mut().layer = target;
        show_spec(ctx, state);
    }));
    g.on_layer_set_effect(handler!(|ctx, state, i| {
        let next = layer_effects()
            .nth(i as usize)
            .and_then(EffectSpec::default_for);
        if let Some(next) = next {
            edit_layer(ctx, state, |layer| layer.effect = next);
        }
    }));
    g.on_layer_set_blend(handler!(|ctx, state, i| {
        if let Some(blend) = BlendMode::ALL.get(i as usize) {
            edit_layer(ctx, state, |layer| layer.blend = *blend);
        }
    }));
    g.on_layer_set_opacity(handler!(|ctx, state, v| {
        edit_layer(ctx, state, |layer| layer.opacity = v);
    }));
    g.on_layer_set_limited(handler!(|ctx, state, limited| {
        edit_layer(ctx, state, |layer| {
            layer.region = limited.then_some(Region::FULL)
        });
    }));

    let s = state.clone();
    ctx.on_slice(move |ctx, slice, value| on_slice(ctx, &s, slice, value));

    let timer = slint::Timer::default();
    let c = ctx.clone();
    timer.start(slint::TimerMode::Repeated, FRAME, move || {
        animate(&c, &state)
    });
    // Runs for the lifetime of the window.
    std::mem::forget(timer);
}

fn ctx_pause(ctx: &Ctx, paused: bool) {
    ctx.act("lighting.pause", json!({ "paused": paused }), "");
}

fn on_slice(ctx: &Ctx, state: &Shared, slice: &str, value: &Value) {
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    match slice {
        "effect" => {
            let mut s = state.borrow_mut();
            if recent(s.edited) {
                return;
            }
            if let Ok(spec) = serde_json::from_value::<EffectSpec>(value.clone()) {
                if spec != s.spec {
                    s.effect = spec.build_with(&s.context);
                    s.spec = spec;
                }
            }
            drop(s);
            // Also on equal values: labels may need the new language.
            show_tiles(&mut state.borrow_mut());
            show_spec(ctx, state);
            show_installed(ctx, state, &ctx.slice("marketplace"));
        }
        "diagnostics" => {
            if let (Some(b), false) = (
                value["brightness"].as_f64(),
                recent(state.borrow().brightness_edited),
            ) {
                g.set_brightness(b as f32);
            }
            let paused = value["conflicts"]
                .as_array()
                .is_some_and(|c| c.iter().any(|n| n == "Paused by you"));
            g.set_on(!paused);
        }
        "devices" => show_devices(ctx, state, value),
        "custom_effects" => {
            let names: Vec<SharedString> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| Some(n.as_str()?.into()))
                .collect();
            g.set_saved(ModelRc::new(VecModel::from(names)));
        }
        "marketplace" => show_installed(ctx, state, value),
        _ => {}
    }
}

/// Spec for an installed marketplace effect with its declared defaults.
pub fn installed_spec(status: &Value, id: &str) -> Option<EffectSpec> {
    let packages = status["packages"]["installed"].as_array()?;
    let package = packages.iter().find(|p| p["id"] == id)?;
    let parameters = package["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["key"].as_str()?.to_owned(), p["default"].as_f64()?)))
        .collect();
    Some(EffectSpec::Marketplace {
        id: id.to_owned(),
        version: package["version"].as_str()?.to_owned(),
        parameters,
    })
}

/// A `#rrggbb` preview colour of a package.
pub fn hex_color(hex: Option<&str>) -> slint::Color {
    let v = hex
        .and_then(|h| u32::from_str_radix(h.strip_prefix('#')?, 16).ok())
        .unwrap_or(0x303030);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Id, name and preview colours of the installed, enabled packages.
fn installed_effects(status: &Value) -> Vec<(&str, &str, [slint::Color; 2])> {
    let disabled = status["packages"]["disabled"].as_array();
    status["packages"]["installed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let id = p["id"].as_str()?;
            if disabled.is_some_and(|d| d.iter().any(|d| d == id)) {
                return None;
            }
            let preview = [0, 1].map(|i| hex_color(p["preview"][i].as_str()));
            Some((id, p["name"].as_str().unwrap_or(id), preview))
        })
        .collect()
}

fn gradient_image([from, to]: [slint::Color; 2]) -> slint::Image {
    let mut canvas = Canvas::new(48, 20);
    let (w, h) = (canvas.width(), canvas.height());
    for x in 0..w {
        let at = x as f32 / (w - 1) as f32;
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * at) as u8;
        let rgb = Rgb::new(
            mix(from.red(), to.red()),
            mix(from.green(), to.green()),
            mix(from.blue(), to.blue()),
        );
        for y in 0..h {
            canvas.set(x, y, rgb);
        }
    }
    scene::canvas_image(&canvas)
}

fn show_installed(ctx: &Ctx, state: &Shared, status: &Value) {
    let active = match &state.borrow().spec {
        EffectSpec::Marketplace { id, .. } => id.clone(),
        _ => String::new(),
    };
    let effects = installed_effects(status);
    // The status may arrive after the effect, so the panel title is set here too.
    if let Some((_, name, _)) = effects.iter().find(|(id, ..)| *id == active) {
        ctx.ui()
            .global::<Lighting>()
            .set_current_label((*name).into());
    }
    let tiles: Vec<EffectTile> = effects
        .into_iter()
        .map(|(id, name, preview)| EffectTile {
            name: id.into(),
            label: name.into(),
            hint: "".into(),
            preview: gradient_image(preview),
            active: id == active,
        })
        .collect();
    ctx.ui()
        .global::<Lighting>()
        .set_installed(ModelRc::new(VecModel::from(tiles)));
}

fn sources(devices: &Value) -> Vec<scene::Source> {
    devices
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| scene::Source {
            id: d["info"]["id"].as_str().unwrap_or_default().to_owned(),
            name: d["info"]["name"].as_str().unwrap_or_default().to_owned(),
            kind: d["info"]["kind"].as_str().unwrap_or("Other").to_owned(),
            leds: d["leds"].as_u64().unwrap_or(0) as usize,
            region: serde_json::from_value(d["region"].clone()).unwrap_or(Region::FULL),
            orientation: serde_json::from_value(d["orientation"].clone()).unwrap_or_default(),
            brightness: d["brightness"].as_f64().unwrap_or(1.0) as f32,
            online: d["status"] == "Connected",
        })
        .collect()
}

fn show_devices(ctx: &Ctx, state: &Shared, devices: &Value) {
    let next = sources(devices);
    let mut s = state.borrow_mut();
    // Frame counters change every second; rebuild only for real changes.
    if next == s.sources {
        return;
    }
    s.scene = scene::arrange(&next, STAGE_ASPECT);
    s.sources = next;
    let shapes = |shapes: &[scene::Shape]| {
        let shapes: Vec<Shape> = shapes
            .iter()
            .map(|s| Shape {
                x: s.x,
                y: s.y,
                w: s.w,
                h: s.h,
                r: s.r,
            })
            .collect();
        ModelRc::new(VecModel::from(shapes))
    };
    s.colors = s
        .scene
        .devices
        .iter()
        .map(|d| Rc::new(VecModel::from(vec![slint::Color::default(); d.leds.len()])))
        .collect();
    let rows: Vec<StageDevice> = s
        .scene
        .devices
        .iter()
        .zip(&s.colors)
        .map(|(d, colors)| StageDevice {
            id: d.id.as_str().into(),
            name: d.name.as_str().into(),
            x: d.x,
            y: d.y,
            w: d.w,
            h: d.h,
            bodies: shapes(&d.bodies),
            leds: shapes(&d.leds),
            colors: colors.clone().into(),
            online: d.online,
        })
        .collect();
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    g.set_scene_width(s.scene.w.max(1.0));
    g.set_scene_height(s.scene.h.max(1.0));
    g.set_devices(ModelRc::new(VecModel::from(rows)));
}

/// Moves the demo audio signal, so sound effects are recognisable previews.
/// The daemon uses the real signal; this never leaves the window.
fn demo_audio(audio: &Mutex<AudioFeatures>, seconds: f32) {
    let mut a = audio.lock().unwrap_or_else(|e| e.into_inner());
    let beat = (1.0 - (seconds * 2.0).fract()).powi(3);
    for (i, band) in a.bands.iter_mut().enumerate() {
        let i = i as f32;
        *band = (0.35 + 0.35 * (seconds * (1.7 + i * 0.6) + i).sin() + 0.3 * beat).clamp(0.05, 1.0);
    }
    a.level = 0.25 + 0.6 * beat;
}

fn tile_preview(tile: &mut Tile, at: Duration) -> slint::Image {
    let mut canvas = Canvas::new(48, 20);
    if tile.name == "screen_ambience" {
        // Needs the live screen; show a sunset instead of a black tile.
        canvas.paint(|x, y| {
            let (r, g, b) = (
                250.0 - 120.0 * y,
                90.0 + 90.0 * (1.0 - y) * x,
                70.0 + 150.0 * y,
            );
            Rgb::new(r as u8, g as u8, b as u8)
        });
    } else {
        tile.effect.render(at, &mut canvas);
    }
    scene::canvas_image(&canvas)
}

fn show_tiles(s: &mut State) {
    demo_audio(&s.audio, 0.6);
    let active = s.spec.name();
    let rows: Vec<_> = s
        .tiles
        .iter_mut()
        .map(|tile| EffectTile {
            name: tile.name.into(),
            label: label(tile.name).into(),
            hint: "".into(),
            preview: tile_preview(tile, Duration::from_millis(1500)),
            active: tile.name == active,
        })
        .collect();
    s.tile_model.set_vec(rows);
}

/// One frame of the stage and of the tile under the pointer.
fn animate(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let minimized = ui.window().is_minimized() || !ui.window().is_visible();
    ctx.set_hidden(minimized);
    if minimized || !matches!(ctx.page(), 0 | 1) {
        return;
    }
    let mut guard = state.borrow_mut();
    let s = &mut *guard;
    let at = s.started.elapsed();
    demo_audio(&s.audio, at.as_secs_f32());
    s.effect.render(at, &mut s.canvas);
    if ctx.page() == 1 {
        ui.global::<crate::ui::Devices>()
            .set_canvas(scene::canvas_image(&s.canvas));
        return;
    }
    let g = ui.global::<Lighting>();
    let brightness = g.get_brightness();
    let colors: Vec<Vec<Rgb>> = s
        .scene
        .devices
        .iter()
        .map(|d| scene::colors(d, &s.canvas, brightness))
        .collect();
    for (model, colors) in s.colors.iter().zip(&colors) {
        for (i, c) in colors.iter().enumerate() {
            // An unlit LED stays visible as a dark cap.
            let [r, g, b] = c.to_array().map(|v| v.max(26));
            let next = slint::Color::from_rgb_u8(r, g, b);
            if model.row_data(i) != Some(next) {
                model.set_row_data(i, next);
            }
        }
    }
    g.set_glow(scene::glow(&s.scene, &colors));
    if let Some(i) = s.tiles.iter().position(|tile| tile.name == s.hovered) {
        if let Some(mut row) = s.tile_model.row_data(i) {
            row.preview = tile_preview(&mut s.tiles[i], at);
            s.tile_model.set_row_data(i, row);
        }
    }
}

/// Changes the effect locally and in the daemon.
fn edit(ctx: &Ctx, state: &Shared, change: impl FnOnce(&mut EffectSpec)) {
    {
        let mut s = state.borrow_mut();
        change(&mut s.spec);
        s.effect = s.spec.build_with(&s.context);
        s.edited = Some(Instant::now());
        ctx.act("effects.set", json!(s.spec), "");
        let active = s.spec.name();
        for i in 0..s.tile_model.row_count() {
            if let Some(mut row) = s.tile_model.row_data(i) {
                if row.active != (row.name == active) {
                    row.active = !row.active;
                    s.tile_model.set_row_data(i, row);
                }
            }
        }
    }
    show_spec(ctx, state);
}

fn edit_layer(ctx: &Ctx, state: &Shared, change: impl FnOnce(&mut Layer)) {
    let index = state.borrow().layer;
    edit(ctx, state, |spec| {
        if let EffectSpec::Layers { layers } = spec {
            if let Some(layer) = layers.get_mut(index) {
                change(layer);
            }
        }
    });
}

/// Sets one serialized field, keeping the previous spec if it does not fit.
pub(crate) fn with_field(spec: &EffectSpec, key: &str, value: Value) -> Option<EffectSpec> {
    let mut object = serde_json::to_value(spec).ok()?;
    let slot = match key.strip_prefix("param:") {
        Some(name) => object.get_mut("parameters")?.get_mut(name)?,
        None => object.get_mut(key)?,
    };
    *slot = if slot.is_u64() && value.is_f64() {
        json!(value.as_f64()?.round() as u64)
    } else {
        value
    };
    serde_json::from_value(object).ok()
}

fn edit_field(ctx: &Ctx, state: &Shared, key: &str, value: Value) {
    if let Some(axis) = key.strip_prefix("area:") {
        let v = value.as_f64().unwrap_or(0.0) as f32;
        edit_layer(ctx, state, |layer| {
            if let Some(r) = &mut layer.region {
                match axis {
                    "x" => r.x = v.min(1.0 - r.w),
                    "y" => r.y = v.min(1.0 - r.h),
                    "w" => r.w = v.min(1.0 - r.x),
                    _ => r.h = v.min(1.0 - r.y),
                }
            }
        });
        return;
    }
    let layered = matches!(state.borrow().spec, EffectSpec::Layers { .. });
    if layered {
        edit_layer(ctx, state, |layer| {
            if let Some(next) = with_field(&layer.effect, key, value) {
                layer.effect = next;
            }
        });
    } else {
        edit(ctx, state, |spec| {
            if let Some(next) = with_field(spec, key, value) {
                *spec = next;
            }
        });
    }
}

fn layer_effects() -> impl Iterator<Item = &'static str> {
    // Nested custom effects are not allowed.
    EffectSpec::NAMES.into_iter().filter(|n| *n != "layers")
}

/// Key, label, minimum, maximum and step of a numeric parameter. The ranges
/// lie inside what the daemon accepts.
fn range(effect: &str, key: &str) -> Option<(&'static str, f32, f32, f32)> {
    Some(match (effect, key) {
        (_, "speed") => ("lighting.f.speed", -2.0, 2.0, 0.05),
        (_, "scale") => ("lighting.f.cycles", 0.1, 5.0, 0.1),
        ("breathing", "period_ms") => ("lighting.f.breath", 500.0, 10_000.0, 100.0),
        ("color_cycle", "period_ms") => ("lighting.f.cycle", 1000.0, 60_000.0, 500.0),
        ("scanner", "period_ms") => ("lighting.f.sweep", 300.0, 10_000.0, 100.0),
        (_, "period_ms") => ("lighting.f.sparkle", 200.0, 5000.0, 100.0),
        (_, "angle_deg") => ("lighting.f.angle", 0.0, 360.0, 1.0),
        (_, "width") => ("lighting.f.width", 0.02, 0.5, 0.01),
        (_, "density") => ("lighting.f.density", 0.0, 1.0, 0.01),
        (_, "sensitivity") => ("lighting.f.sensitivity", 0.5, 4.0, 0.1),
        (_, "saturation") => ("lighting.f.saturation", 0.5, 2.5, 0.05),
        _ => return None,
    })
}

fn number_text(key: &str, v: f32) -> String {
    match key {
        "period_ms" => format!("{:.1} s", v / 1000.0),
        "angle_deg" => format!("{v:.0}°"),
        "width" | "density" => format!("{:.0} %", v * 100.0),
        "sensitivity" | "saturation" => format!("{v:.1}×"),
        _ => format!("{v:.2}"),
    }
}

pub(crate) fn fields(spec: &EffectSpec) -> Vec<Field> {
    let Ok(Value::Object(object)) = serde_json::to_value(spec) else {
        return Vec::new();
    };
    // Fixed order, colours first.
    const KEYS: [&str; 15] = [
        "color",
        "from",
        "to",
        "low",
        "high",
        "background",
        "speed",
        "scale",
        "period_ms",
        "angle_deg",
        "width",
        "density",
        "sensitivity",
        "saturation",
        "parameters",
    ];
    let mut out = Vec::new();
    for key in KEYS {
        let Some(value) = object.get(key) else {
            continue;
        };
        if let Ok(rgb) = serde_json::from_value::<Rgb>(value.clone()) {
            let label = match key {
                "color" => "lighting.f.colour",
                "from" => "lighting.f.from",
                "to" => "lighting.f.to",
                "low" => "lighting.f.bass",
                "high" => "lighting.f.treble",
                _ => "lighting.f.background",
            };
            out.push(Field {
                key: key.into(),
                label: t(label).into(),
                is_color: true,
                color: color(rgb),
                ..Field::default()
            });
        } else if let (Some(v), Some((label, min, max, step))) =
            (value.as_f64(), range(spec.name(), key))
        {
            out.push(Field {
                key: key.into(),
                label: t(label).into(),
                value: v as f32,
                minimum: min,
                maximum: max,
                step,
                text: number_text(key, v as f32).into(),
                ..Field::default()
            });
        }
    }
    out
}

/// Updates rows in place while the shape is the same, so a slider that is
/// being dragged keeps its element.
pub(crate) fn update_fields(model: &VecModel<Field>, next: Vec<Field>) {
    let same = model.row_count() == next.len()
        && next.iter().enumerate().all(|(i, f)| {
            model.row_data(i).is_some_and(|old| {
                old.key == f.key && old.label == f.label && old.maximum == f.maximum
            })
        });
    if !same {
        model.set_vec(next);
        return;
    }
    for (i, field) in next.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&field) {
            model.set_row_data(i, field);
        }
    }
}

fn show_spec(ctx: &Ctx, state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    let name = s.spec.name();
    g.set_current_label(
        match &s.spec {
            EffectSpec::Marketplace { id, .. } => installed_effects(&ctx.slice("marketplace"))
                .iter()
                .find(|(installed, ..)| installed == id)
                .map_or_else(|| id.clone(), |(_, name, _)| (*name).to_owned()),
            _ => label(name),
        }
        .into(),
    );
    g.set_mirrors_screen(name == "screen_ambience");
    let note = match name {
        "audio_pulse" => "lighting.note.audioPulse",
        "audio_spectrum" => "lighting.note.audioSpectrum",
        "screen_ambience" => "lighting.note.screen",
        "layers" => "lighting.layer.note",
        _ => "",
    };
    g.set_note(if note.is_empty() {
        "".into()
    } else {
        t(note).into()
    });
    let EffectSpec::Layers { layers } = &s.spec else {
        g.set_layered(false);
        update_fields(&s.fields, fields(&s.spec));
        return;
    };
    let index = s.layer.min(layers.len().saturating_sub(1));
    let rows: Vec<LayerRow> = layers
        .iter()
        .map(|l| LayerRow {
            label: label(l.effect.name()).into(),
            blend: "".into(),
        })
        .collect();
    let strings = |items: Vec<String>| {
        ModelRc::new(VecModel::from(
            items
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        ))
    };
    g.set_layers(ModelRc::new(VecModel::from(rows)));
    g.set_layer(index as i32);
    if let Some(layer) = layers.get(index) {
        g.set_layer_effects(strings(layer_effects().map(label).collect()));
        g.set_layer_effect(
            layer_effects()
                .position(|n| n == layer.effect.name())
                .map_or(-1, |i| i as i32),
        );
        let blend_key = |b: &BlendMode| {
            let name = serde_json::to_value(b)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned));
            t(&format!("lighting.blend.{}", name.unwrap_or_default()))
        };
        g.set_blends(strings(BlendMode::ALL.iter().map(blend_key).collect()));
        g.set_layer_blend(
            BlendMode::ALL
                .iter()
                .position(|b| *b == layer.blend)
                .map_or(-1, |i| i as i32),
        );
        g.set_layer_opacity(layer.opacity);
        g.set_layer_limited(layer.region.is_some());
        let area = layer.region.map(|r| {
            [
                ("x", "layout.left", r.x, 0.0),
                ("y", "layout.top", r.y, 0.0),
                ("w", "layout.width", r.w, 0.01),
                ("h", "layout.height", r.h, 0.01),
            ]
            .map(|(key, label, value, minimum)| Field {
                key: format!("area:{key}").into(),
                label: t(label).into(),
                value,
                minimum,
                maximum: 1.0,
                step: 0.01,
                text: format!("{:.0} %", value * 100.0).into(),
                ..Field::default()
            })
            .to_vec()
        });
        g.set_layer_area(ModelRc::new(VecModel::from(area.unwrap_or_default())));
        update_fields(&s.fields, fields(&layer.effect));
    }
    g.set_layered(true);
    s.layer = index;
}

/// A realistic `marketplace.status` reply for tests.
#[cfg(test)]
pub(crate) mod tests_status {
    use serde_json::{json, Value};

    fn entry(id: &str, name: &str, version: &str) -> Value {
        json!({
            "publisher": {"id": "leotrax3d", "name": "freeRGB Team"},
            "id": id, "version": version, "api": 1, "name": name,
            "description": format!("{name} effect"), "category": "Ambient",
            "preview": ["#102040", "#40ffb0"],
            "parameters": [
                {"key": "speed", "label": "Speed", "min": 0.1, "max": 4.0, "default": 1.0, "step": 0.1},
                {"key": "intensity", "label": "Intensity", "min": 0.0, "max": 1.0, "default": 0.8, "step": 0.05}
            ],
            "permissions": [],
            "artifact": {"url": format!("{id}-{version}.wasm"), "target": "wasm32-unknown-unknown",
                         "size": 100, "sha256": "0".repeat(64)}
        })
    }

    pub(crate) fn status() -> Value {
        json!({
            "packages": {
                "source": "github:leotrax3d/freeRGB@effects",
                "catalog": [entry("aurora", "Aurora", "1.0.1"), entry("comet", "Comet", "1.0.0")],
                "installed": [entry("aurora", "Aurora", "1.0.0"), entry("retired", "Retired", "0.9.0")],
                "disabled": ["retired"],
                "job": {"action": "install", "id": "comet", "stage": "downloading", "bytes": 50, "total": 100},
                "error": null, "failure": null, "ratings": {},
                "community": {"online": false, "count_downloads": false}
            },
            "active": {"type": "marketplace", "id": "aurora", "version": "1.0.0",
                       "parameters": {"speed": 2.5, "intensity": 0.8}},
            "runtime_error": null, "runtime_error_code": null
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_effects_use_the_declared_parameter_keys() {
        let status = tests_status::status();
        let spec = installed_spec(&status, "aurora").unwrap();
        spec.validate().unwrap();
        assert_eq!(
            serde_json::to_value(&spec).unwrap(),
            json!({"type": "marketplace", "id": "aurora", "version": "1.0.0",
                   "parameters": {"speed": 1.0, "intensity": 0.8}})
        );
        assert_eq!(installed_spec(&status, "comet"), None);
        let shown = installed_effects(&status);
        assert_eq!(shown.len(), 1, "disabled packages cannot be selected");
        assert_eq!((shown[0].0, shown[0].1), ("aurora", "Aurora"));
        assert_eq!(shown[0].2[1], hex_color(Some("#40ffb0")));
    }

    #[test]
    fn every_effect_parameter_has_a_control_inside_the_daemon_limits() {
        for name in EffectSpec::NAMES.iter().filter(|n| **n != "layers") {
            let spec = EffectSpec::default_for(name).unwrap();
            let object = serde_json::to_value(&spec).unwrap();
            let shown = fields(&spec);
            assert_eq!(shown.len(), object.as_object().unwrap().len() - 1, "{name}");
            for field in shown.iter().filter(|f| !f.is_color) {
                for v in [field.minimum, field.maximum] {
                    let next = with_field(&spec, &field.key, json!(v)).unwrap();
                    next.validate().unwrap();
                }
            }
        }
    }

    #[test]
    fn unknown_fields_leave_the_effect_unchanged() {
        let spec = EffectSpec::default_for("solid").unwrap();
        assert_eq!(with_field(&spec, "speed", json!(1.0)), None);
        assert_eq!(with_field(&spec, "color", json!("nonsense")), None);
    }
}
