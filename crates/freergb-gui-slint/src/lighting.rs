//! Lighting page: live stage, effect tiles, inspector and the layer editor.

use crate::ctx::Ctx;
use crate::effect_texts;
use crate::i18n::{t, tf};
use crate::live;
use crate::matrix::{self, Matrix};
use crate::scene;
use crate::targets::{self, Owns, Span, Target, ZoneLeds};
use crate::ui::{EffectTile, Field, LayerRow, Lighting, SavedSet, StageDevice};
use freergb_core::{AudioFeatures, Canvas, LedLayout, Region, Rgb, ScreenFrame};
use freergb_effects::layers::{BlendMode, Layer};
use freergb_effects::{Effect, EffectContext, EffectSpec, ScreenHandle};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelExt, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Local edits win over polled values for this long.
const EDIT_GRACE: Duration = Duration::from_millis(1500);
/// The stage follows the service, which sends 20 pictures a second.
const FRAME: Duration = Duration::from_millis(33);
/// The effect tiles are far cheaper to draw than the stage and play smoothly.
const TILE_FRAME: Duration = Duration::from_millis(16);
/// Height of an effect tile as a share of its width.
const TILE_SHAPE: f32 = 0.4;
pub const STAGE_ASPECT: f32 = 1.9;

/// Effects that suit any device and need neither sound nor screen.
const FIRST: [&str; 6] = [
    "solid",
    "rainbow_wave",
    "breathing",
    "gradient",
    "color_cycle",
    "twinkle",
];

struct Tile {
    name: &'static str,
    /// What choosing the tile gives, so its picture shows just that.
    spec: EffectSpec,
    effect: Box<dyn Effect>,
    lights: Canvas,
}

/// A running preview of an effect that single devices or zones have.
struct Run {
    spec: EffectSpec,
    effect: Box<dyn Effect>,
    canvas: Canvas,
}

struct State {
    /// The effect the page shows and edits: that of `target`.
    spec: EffectSpec,
    /// `None` = all devices, so the main effect.
    target: Option<Target>,
    main: EffectSpec,
    owns: Owns,
    /// Settings each effect had last, by `memory_key`.
    used: BTreeMap<String, EffectSpec>,
    /// The colour the user chose last; the next effect starts with it.
    color: Option<Rgb>,
    runs: Vec<Run>,
    /// Suggested zones of the targeted device.
    suggested: Vec<ZoneLeds>,
    /// Preview of the main effect.
    effect: Box<dyn Effect>,
    started: Instant,
    canvas: Canvas,
    edited: Option<Instant>,
    brightness_edited: Option<Instant>,
    layer: usize,
    sources: Vec<scene::Source>,
    /// LED positions per device id, as far as the service told them.
    places: BTreeMap<String, Vec<(f32, f32)>>,
    scene: scene::Scene,
    /// The drawn devices and what they show, in the order of `scene`.
    pictures: Rc<VecModel<slint::Image>>,
    shown: Vec<Vec<Rgb>>,
    /// Screen pixels per pixel of the drawing.
    pitch: usize,
    tiles: Vec<Tile>,
    tile_model: Rc<VecModel<EffectTile>>,
    /// Colours of the installed effects in `installed_model`.
    installed: Vec<[Rgb; 2]>,
    installed_model: Rc<VecModel<EffectTile>>,
    matrix: Matrix,
    fields: Rc<VecModel<Field>>,
    /// Contents of the library of custom effects, as far as they are read.
    library: BTreeMap<String, EffectSpec>,
    context: EffectContext,
    audio: Arc<Mutex<AudioFeatures>>,
    screen: ScreenHandle,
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
    let screen: ScreenHandle = Arc::default();
    let context = EffectContext {
        audio: Some(audio.clone()),
        screen: Some(screen.clone()),
        ..EffectContext::default()
    };
    let spec = EffectSpec::default_for("rainbow_wave").expect("known effect");
    let tiles = EffectSpec::NAMES
        .iter()
        .filter_map(|name| {
            let spec = EffectSpec::default_for(name)?;
            Some(Tile {
                name,
                effect: spec.build_with(&context),
                spec,
                lights: Canvas::new(1, 1),
            })
        })
        .collect();
    let state: Shared = Rc::new(RefCell::new(State {
        effect: spec.build_with(&context),
        main: spec.clone(),
        spec,
        target: None,
        owns: Owns::new(),
        used: BTreeMap::new(),
        color: None,
        runs: Vec::new(),
        suggested: Vec::new(),
        started: Instant::now(),
        canvas: Canvas::new(128, 48),
        edited: None,
        brightness_edited: None,
        layer: 0,
        sources: Vec::new(),
        places: BTreeMap::new(),
        scene: scene::Scene::default(),
        pictures: Rc::default(),
        shown: Vec::new(),
        pitch: 0,
        tiles,
        tile_model: Rc::default(),
        installed: Vec::new(),
        installed_model: Rc::default(),
        matrix: Matrix::new(164, 66, 1.0),
        fields: Rc::default(),
        library: BTreeMap::new(),
        context,
        audio,
        screen,
    }));

    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    g.set_effects(state.borrow().tile_model.clone().into());
    g.set_installed(state.borrow().installed_model.clone().into());
    g.set_tile_shape(TILE_SHAPE);
    g.set_fields(state.borrow().fields.clone().into());
    show_tiles(&mut state.borrow_mut());
    // The first-run setup offers a few of them.
    let tiles = state.borrow().tile_model.clone();
    ui.global::<crate::ui::Onboarding>()
        .set_effects(ModelRc::new(
            tiles.filter(|tile| FIRST.contains(&tile.name.as_str())),
        ));
    show_spec(ctx, &state);

    macro_rules! handler {
        (|$ctx:ident, $state:ident $(, $arg:ident)*| $body:expr) => {{
            let ($ctx, $state) = (ctx.clone(), state.clone());
            move |$($arg),*| { let ($ctx, $state) = (&$ctx, &$state); $body }
        }};
    }

    g.on_select_effect(handler!(|ctx, state, name| {
        // A device that follows the others may be given the same effect as its own.
        let new = {
            let s = state.borrow();
            let own = targets::shown(&s.owns, &s.main, s.target.as_ref()).2;
            s.spec.name() != name.as_str() || (s.target.is_some() && !own)
        };
        let spec = state.borrow().wanted(&name);
        choose(ctx, state, spec.filter(|_| new));
    }));
    g.on_select_installed(handler!(|ctx, state, id| {
        // Choosing it again would reset its settings.
        let new = {
            let s = state.borrow();
            let own = targets::shown(&s.owns, &s.main, s.target.as_ref()).2;
            let same =
                matches!(&s.spec, EffectSpec::Marketplace { id: active, .. } if *active == *id);
            !same || (s.target.is_some() && !own)
        };
        choose(
            ctx,
            state,
            installed_spec(&ctx.slice("marketplace"), &id).filter(|_| new),
        );
    }));
    g.on_select_device(handler!(|ctx, state, id| {
        let same = |t: &Target| t.device == id.as_str();
        let again = state.borrow().target.as_ref().is_some_and(same);
        let device = (!id.is_empty() && !again).then(|| id.to_string());
        select_device(ctx, state, device);
    }));
    g.on_show_device(handler!(|ctx, state, id| {
        select_device(ctx, state, Some(id.to_string()));
    }));
    g.on_select_target(handler!(|ctx, state, i| {
        let device = (i as usize)
            .checked_sub(1)
            .and_then(|i| Some(state.borrow().sources.get(i)?.id.clone()));
        select_device(ctx, state, device);
    }));
    g.on_select_zone(handler!(|ctx, state, i| {
        {
            let mut s = state.borrow_mut();
            let zone = (i as usize)
                .checked_sub(1)
                .and_then(|i| zones(&s).get(i).cloned());
            if let Some(target) = &mut s.target {
                target.zone = zone;
            }
        }
        show_target_change(ctx, state);
    }));
    g.on_reset_target(handler!(|ctx, state| {
        assign(ctx, state, None, Span::Target);
        show_target_change(ctx, state);
    }));
    g.on_same_everywhere(handler!(|ctx, state| {
        {
            let mut s = state.borrow_mut();
            s.owns.clear();
            s.sync_runs();
            s.edited = Some(Instant::now());
        }
        send(ctx, state, "device_effects.clear", json!({}));
        show_target_change(ctx, state);
    }));
    g.on_set_flow(handler!(|ctx, state, flow| {
        let spec = state.borrow().spec.clone();
        let span = if flow { Span::Canvas } else { Span::Target };
        assign(ctx, state, Some(spec), span);
        show_target(ctx, state);
    }));
    g.on_set_number(handler!(|ctx, state, key, value| {
        edit_field(ctx, state, &key, json!(value));
    }));
    g.on_set_flag(handler!(|ctx, state, key, value| {
        // The settings of installed effects are all numbers.
        let value = match key.starts_with("param:") {
            true => json!(f32::from(value)),
            false => json!(value),
        };
        edit_field(ctx, state, &key, value);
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
    g.on_apply_saved(handler!(|ctx, state, name| {
        let state = state.clone();
        ctx.call(
            "custom_effects.get",
            json!({ "name": name.as_str() }),
            move |ctx, reply| match reply.map(serde_json::from_value) {
                Ok(Ok(spec)) => choose(ctx, &state, Some(spec)),
                Ok(Err(error)) => ctx.toast_error(&error.to_string()),
                Err(error) => ctx.fail(&error),
            },
        );
    }));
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
            let spec = state.borrow().spec.clone();
            let params = json!({ "name": name, "effect": spec });
            let state = state.clone();
            ctx.call(
                "custom_effects.save",
                params,
                move |ctx, reply| match reply {
                    Ok(_) => {
                        state.borrow_mut().library.insert(name, spec);
                        show_sets(ctx, &state.borrow());
                        ctx.toast(&done);
                    }
                    Err(error) => ctx.fail(&error),
                },
            );
        }
    }));
    g.on_apply_set(handler!(|ctx, state, name, built_in| {
        let status = ctx.slice("marketplace");
        let saved = if built_in {
            let presets = presets(&state.borrow().spec, &status);
            presets.into_iter().find(|(n, _)| n == name.as_str())
        } else {
            let library = &state.borrow().library;
            library
                .get_key_value(name.as_str())
                .map(|(n, s)| (n.clone(), s.clone()))
        };
        if let Some((_, saved)) = saved {
            edit(ctx, state, |spec| take_settings(spec, &saved, &status));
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
        let i = i as usize;
        {
            // The layer being edited stays the same one.
            let mut s = state.borrow_mut();
            if i < s.layer {
                s.layer -= 1;
            }
        }
        edit(ctx, state, |spec| {
            if let EffectSpec::Layers { layers } = spec {
                if layers.len() > 1 && i < layers.len() {
                    layers.remove(i);
                }
            }
        });
    }));
    g.on_layer_move(handler!(|ctx, state, i, by| {
        let (from, to) = (i as usize, (i + by).max(0) as usize);
        edit(ctx, state, |spec| {
            if let EffectSpec::Layers { layers } = spec {
                if from.max(to) < layers.len() {
                    layers.swap(from, to);
                }
            }
        });
        {
            let mut s = state.borrow_mut();
            s.layer = after_swap(s.layer, from, to);
        }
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

    let repeat = |every: Duration, step: fn(&Ctx, &Shared)| {
        let timer = slint::Timer::default();
        let (ctx, state) = (ctx.clone(), state.clone());
        timer.start(slint::TimerMode::Repeated, every, move || {
            step(&ctx, &state)
        });
        // Runs for the lifetime of the window.
        std::mem::forget(timer);
    };
    repeat(FRAME, animate);
    repeat(TILE_FRAME, animate_tiles);
}

/// Whoever picks an effect wants to see it, so this also switches the light on.
fn choose(ctx: &Ctx, state: &Shared, spec: Option<EffectSpec>) {
    if let Some(spec) = spec {
        pick(ctx, state, spec);
    }
    switch_on(ctx);
}

/// Ends a pause the user made; the switch follows at once.
pub fn switch_on(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    if !g.get_on() {
        g.set_on(true);
        ctx_pause(ctx, false);
    }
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
                s.set_main(spec);
            }
            drop(s);
            // Also on equal values: labels may need the new language.
            show_target_change(ctx, state);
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
        "devices" => {
            g.set_no_devices(value.as_array().is_some_and(Vec::is_empty));
            show_devices(ctx, state, value);
            read_owns(ctx, state, value);
        }
        "custom_effects" => {
            let names: Vec<SharedString> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| Some(n.as_str()?.into()))
                .collect();
            read_library(ctx, state, &names);
            g.set_saved(ModelRc::new(VecModel::from(names)));
        }
        "marketplace" => {
            show_installed(ctx, state, value);
            // The status may arrive after the effect; its settings come from here.
            if matches!(state.borrow().spec, EffectSpec::Marketplace { .. }) {
                show_spec(ctx, state);
            }
        }
        _ => {}
    }
}

/// Reads the library entries that are not known yet and forgets deleted ones.
fn read_library(ctx: &Ctx, state: &Shared, names: &[SharedString]) {
    let missing: Vec<String> = {
        let mut s = state.borrow_mut();
        s.library.retain(|name, _| names.iter().any(|n| n == name));
        let unread = names.iter().filter(|n| !s.library.contains_key(n.as_str()));
        unread.map(|n| n.to_string()).collect()
    };
    show_sets(ctx, &state.borrow());
    for name in missing {
        let state = state.clone();
        let params = json!({ "name": name });
        ctx.call("custom_effects.get", params, move |ctx, reply| {
            if let Ok(Ok(spec)) = reply.map(serde_json::from_value) {
                state.borrow_mut().library.insert(name, spec);
                show_sets(ctx, &state.borrow());
            }
        });
    }
}

/// The saved settings of the installed effect the page shows.
fn show_sets(ctx: &Ctx, s: &State) {
    let sets = saved_sets(&s.spec, &s.library, &ctx.slice("marketplace"));
    let g = ctx.ui();
    let g = g.global::<Lighting>();
    g.set_installed_shown(matches!(s.spec, EffectSpec::Marketplace { .. }));
    g.set_sets(ModelRc::new(VecModel::from(sets)));
}

/// The presets an installed effect brings along, on top of the settings shown.
fn presets(shown: &EffectSpec, status: &Value) -> Vec<(String, EffectSpec)> {
    let EffectSpec::Marketplace { id, .. } = shown else {
        return Vec::new();
    };
    let installed = status["packages"]["installed"].as_array();
    let package = installed.and_then(|list| list.iter().find(|p| p["id"].as_str() == Some(id)));
    package
        .and_then(|p| p["presets"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|preset| {
            let mut spec = shown.clone();
            if let EffectSpec::Marketplace { parameters, .. } = &mut spec {
                for (key, value) in preset["values"].as_object()? {
                    parameters.insert(key.clone(), value.as_f64()?);
                }
            }
            Some((preset["name"].as_str()?.to_owned(), spec))
        })
        .collect()
}

/// A slider or switch at zero turns off the colours whose key starts with its
/// own, like `extra` does with `extra1`.
fn is_used(color: &Field, fields: &[Field]) -> bool {
    !fields
        .iter()
        .any(|f| !f.is_color && f.value == 0.0 && color.key.starts_with(f.key.as_str()))
}

fn saved_sets(
    shown: &EffectSpec,
    library: &BTreeMap<String, EffectSpec>,
    status: &Value,
) -> Vec<SavedSet> {
    let EffectSpec::Marketplace { id, .. } = shown else {
        return Vec::new();
    };
    let current = package_fields(shown, status);
    let set = |name: &str, spec: &EffectSpec, built_in| {
        let fields = package_fields(spec, status);
        let colors: Vec<slint::Color> = fields
            .iter()
            .filter(|f| f.is_color)
            .take(5)
            .filter(|color| is_used(color, &fields))
            .map(|f| f.color)
            .collect();
        SavedSet {
            name: name.into(),
            active: !fields.is_empty() && fields == current,
            built_in,
            colors: ModelRc::new(VecModel::from(colors)),
        }
    };
    let presets = presets(shown, status);
    let presets = presets.iter().map(|(name, spec)| set(name, spec, true));
    let saved = library
        .iter()
        .filter(|(_, spec)| matches!(spec, EffectSpec::Marketplace { id: of, .. } if of == id))
        .map(|(name, spec)| set(name, spec, false));
    presets.chain(saved).collect()
}

/// Takes over saved settings. The version stays the installed one, settings it
/// does not have are left out and those that were not saved get the value the
/// package has for that.
fn take_settings(spec: &mut EffectSpec, saved: &EffectSpec, status: &Value) {
    if let (
        EffectSpec::Marketplace { id, parameters, .. },
        EffectSpec::Marketplace {
            id: of,
            parameters: from,
            ..
        },
    ) = (spec, saved)
    {
        if id != of {
            return;
        }
        if let Some(EffectSpec::Marketplace {
            parameters: mut next,
            ..
        }) = installed_spec(status, id)
        {
            let missing = missing_values(status, id);
            for (key, value) in &mut next {
                let saved = from.get(key).or_else(|| missing.get(key));
                *value = saved.copied().unwrap_or(*value);
            }
            *parameters = next;
        }
    }
}

/// Where the layer at `at` is after two layers changed places.
fn after_swap(at: usize, a: usize, b: usize) -> usize {
    if at == a {
        b
    } else if at == b {
        a
    } else {
        at
    }
}

/// Spec for an installed marketplace effect with its declared defaults.
fn missing_values(status: &Value, id: &str) -> BTreeMap<String, f64> {
    let installed = status["packages"]["installed"].as_array();
    let package = installed.and_then(|list| list.iter().find(|p| p["id"] == id));
    package
        .and_then(|p| p["parameters"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["key"].as_str()?.to_owned(), p["missing"].as_f64()?)))
        .collect()
}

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

/// A typed code like `#4400b9`, with or without the `#`.
pub fn parse_hex(text: &str) -> Option<slint::Color> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(digits, 16).ok()?;
    Some(slint::Color::from_rgb_u8(
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8,
    ))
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
            Some((id, effect_texts::of(p).0, preview))
        })
        .collect()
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
    let mut guard = state.borrow_mut();
    let s = &mut *guard;
    let seconds = s.started.elapsed().as_secs_f32();
    s.installed = effects
        .iter()
        .map(|(.., preview)| preview.map(|c| Rgb::new(c.red(), c.green(), c.blue())))
        .collect();
    let tiles: Vec<EffectTile> = effects
        .iter()
        .zip(&s.installed)
        .map(|((id, name, _), colors)| EffectTile {
            name: (*id).into(),
            label: (*name).into(),
            hint: "".into(),
            preview: wave_image(s.matrix, *colors, seconds),
            active: *id == active,
        })
        .collect();
    set_rows(&s.installed_model, tiles);
}

/// The parts on the headers of a motherboard and its own lights, as
/// `devices.list` places them.
pub fn part_sources(device: &Value) -> Vec<scene::PartSource> {
    let info = &device["info"];
    let number = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    let region = |v: &Value| serde_json::from_value(v.clone()).unwrap_or(Region::FULL);
    let parts = device["parts"].as_array().into_iter().flatten();
    let mut parts: Vec<_> = parts
        .map(|p| scene::PartSource {
            id: format!(
                "part:{:04x}:{:04x}:{}:{}",
                number(&info["usb_vid"]),
                number(&info["usb_pid"]),
                number(&p["header"]),
                number(&p["part"])
            ),
            name: p["name"].as_str().unwrap_or_default().to_owned(),
            ring: matches!(p["kind"].as_str(), Some("fan" | "pump")),
            fan: p["kind"] == "fan",
            real: (number(&p["start"])..).take(number(&p["leds"])).collect(),
            region: region(&p["region"]),
            orientation: serde_json::from_value(p["orientation"].clone()).unwrap_or_default(),
        })
        .collect();
    let own = own_lights(device);
    if !parts.is_empty() && !own.is_empty() {
        parts.push(scene::PartSource {
            id: format!("{OWN}{}", info["id"].as_str().unwrap_or_default()),
            name: t("cooling.sourceModel.motherboard"),
            ring: false,
            fan: false,
            real: own,
            region: region(&device["onboard"]["region"]),
            orientation: serde_json::from_value(device["orientation"].clone()).unwrap_or_default(),
        });
    }
    parts
}

/// Before the id of a motherboard: its own lights, without what is wired to it.
pub const OWN: &str = "own:";

/// The LEDs of a motherboard that belong to none of its headers.
pub fn own_lights(device: &Value) -> Vec<usize> {
    let leds = device["onboard"]["leds"].as_array().into_iter().flatten();
    leds.filter_map(|v| v.as_u64())
        .map(|v| v as usize)
        .collect()
}

pub fn sources(devices: &Value) -> Vec<scene::Source> {
    devices
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| scene::Source {
            id: d["info"]["id"].as_str().unwrap_or_default().to_owned(),
            name: d["info"]["name"].as_str().unwrap_or_default().to_owned(),
            vendor: d["info"]["vendor"].as_str().unwrap_or_default().to_owned(),
            kind: d["info"]["kind"].as_str().unwrap_or("Other").to_owned(),
            leds: d["leds"].as_u64().unwrap_or(0) as usize,
            places: Vec::new(),
            region: serde_json::from_value(d["region"].clone()).unwrap_or(Region::FULL),
            orientation: serde_json::from_value(d["orientation"].clone()).unwrap_or_default(),
            brightness: d["brightness"].as_f64().unwrap_or(1.0) as f32,
            online: d["status"] == "Connected",
            parts: part_sources(d),
        })
        .collect()
}

impl State {
    fn set_main(&mut self, spec: EffectSpec) {
        if spec != self.main {
            self.effect = spec.build_with(&self.context);
            self.remember(&spec);
            self.main = spec;
        }
    }

    fn remember(&mut self, spec: &EffectSpec) {
        // An untouched effect says nothing about the user's colour.
        if EffectSpec::default_for(spec.name()).is_some_and(|d| d != *spec) {
            self.color = own_color(spec).or(self.color);
        }
        self.used.insert(spec.name().to_owned(), spec.clone());
    }

    /// The effect `name` as the user left it, in the colour chosen last.
    fn wanted(&self, name: &str) -> Option<EffectSpec> {
        let spec = match self.used.get(name) {
            Some(spec) => spec.clone(),
            None => EffectSpec::default_for(name)?,
        };
        let colored = |c| with_field(&spec, "color", json!(c));
        Some(self.color.and_then(colored).unwrap_or(spec))
    }

    /// Keeps one running preview per effect in `owns`.
    fn sync_runs(&mut self) {
        let mut old = std::mem::take(&mut self.runs);
        for spec in targets::specs(&self.owns) {
            if self.runs.iter().any(|r| r.spec == *spec) {
                continue;
            }
            let run = match old.iter().position(|r| r.spec == *spec) {
                Some(i) => old.swap_remove(i),
                None => Run {
                    spec: spec.clone(),
                    effect: spec.build_with(&self.context),
                    canvas: Canvas::new(self.canvas.width(), self.canvas.height()),
                },
            };
            self.runs.push(run);
        }
    }
}

/// The colour of an effect that has just one.
fn own_color(spec: &EffectSpec) -> Option<Rgb> {
    let object = serde_json::to_value(spec).ok()?;
    serde_json::from_value(object.get("color")?.clone()).ok()
}

fn zones(s: &State) -> Vec<ZoneLeds> {
    let own = s.target.as_ref().and_then(|t| s.owns.get(&t.device));
    targets::zones(own, &s.suggested)
}

fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    let items: Vec<SharedString> = items.into_iter().map(Into::into).collect();
    ModelRc::new(VecModel::from(items))
}

/// Takes over the effects per device from `devices.list`.
fn read_owns(ctx: &Ctx, state: &Shared, devices: &Value) {
    let changed = {
        let mut s = state.borrow_mut();
        let gone = |t: &Target| !s.sources.iter().any(|d| d.id == t.device);
        let lost = s.target.as_ref().is_some_and(gone);
        if lost {
            s.target = None;
            s.suggested.clear();
        }
        let next = targets::from_devices(devices);
        let new = !recent(s.edited) && next != s.owns;
        if new {
            s.owns = next;
            s.sync_runs();
        }
        lost || new
    };
    if changed {
        show_target_change(ctx, state);
    } else {
        show_target(ctx, state);
    }
}

fn select_device(ctx: &Ctx, state: &Shared, device: Option<String>) {
    {
        let mut s = state.borrow_mut();
        s.suggested.clear();
        s.target = device.clone().map(|device| Target { device, zone: None });
    }
    show_target_change(ctx, state);
    if let Some(id) = device {
        let state = state.clone();
        ctx.call(
            "device_effects.zones",
            json!({ "id": id }),
            move |ctx, reply| {
                // Without suggestions the device simply stays one piece.
                let zones = reply.ok().and_then(|z| serde_json::from_value(z).ok());
                {
                    let mut s = state.borrow_mut();
                    if s.target.as_ref().is_none_or(|t| t.device != id) {
                        return;
                    }
                    s.suggested = zones.unwrap_or_default();
                }
                show_target(ctx, &state);
            },
        );
    }
}

/// Shows the effect of the current target everywhere on the page.
fn show_target_change(ctx: &Ctx, state: &Shared) {
    {
        let mut s = state.borrow_mut();
        s.spec = targets::shown(&s.owns, &s.main, s.target.as_ref()).0;
        show_tiles(&mut s);
    }
    show_spec(ctx, state);
    show_installed(ctx, state, &ctx.slice("marketplace"));
    show_target(ctx, state);
}

fn show_target(ctx: &Ctx, state: &Shared) {
    let s = state.borrow();
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    let (_, span, own) = targets::shown(&s.owns, &s.main, s.target.as_ref());
    let device = s.target.as_ref().map_or("", |t| t.device.as_str());
    let names = s.sources.iter().map(|d| d.name.clone());
    set_strings(
        g.get_targets(),
        std::iter::once(t("lighting.target.all")).chain(names),
        |m| g.set_targets(m),
    );
    let at = s.sources.iter().position(|d| d.id == device);
    g.set_target(at.map_or(0, |i| i as i32 + 1));
    g.set_target_id(device.into());
    let zones = zones(&s);
    let zone = s.target.as_ref().and_then(|t| t.zone.as_ref());
    let at = zone.and_then(|zone| zones.iter().position(|z| z.name == zone.name));
    let whole = (!zones.is_empty()).then(|| t("lighting.target.whole"));
    set_strings(
        g.get_zones(),
        whole.into_iter().chain(zones.into_iter().map(|z| z.name)),
        |m| g.set_zones(m),
    );
    g.set_zone(at.map_or(0, |i| i as i32 + 1));
    g.set_own(own);
    g.set_flow(span == Span::Canvas);
    let connected = |id: &&String| s.sources.iter().any(|d| d.id == **id);
    let exceptions: Vec<_> = s.owns.keys().filter(connected).collect();
    g.set_exceptions(if exceptions.is_empty() {
        "".into()
    } else {
        // Names say more than a number.
        let name = |id: &&String| {
            let device = s.sources.iter().find(|d| d.id == ***id);
            device.map_or_else(String::new, |d| d.name.to_string())
        };
        let names = exceptions.iter().map(name).collect::<Vec<_>>().join(", ");
        tf("lighting.target.exceptions", &[("count", &names)]).into()
    });
    let devices = ctx.slice("devices");
    let error = devices
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["info"]["id"] == device)
        .and_then(|d| d["effect_error"].as_str());
    g.set_target_error(error.unwrap_or_default().into());
    let rows = g.get_devices();
    for i in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(i) {
            let own = s.owns.contains_key(row.id.as_str());
            if row.own != own {
                row.own = own;
                rows.set_row_data(i, row);
            }
        }
    }
}

/// Replaces a list only when it differs, so an open menu stays as it is.
fn set_strings(
    old: ModelRc<SharedString>,
    next: impl Iterator<Item = String>,
    set: impl FnOnce(ModelRc<SharedString>),
) {
    let next: Vec<String> = next.collect();
    if !old.iter().eq(next.iter().map(SharedString::from)) {
        set(strings(next));
    }
}

fn show_devices(ctx: &Ctx, state: &Shared, devices: &Value) {
    let mut next = sources(devices);
    let mut s = state.borrow_mut();
    let mut unknown = Vec::new();
    for source in &mut next {
        match s.places.get(&source.id).filter(|p| p.len() == source.leds) {
            Some(places) => source.places = places.clone(),
            None => unknown.push(source.id.clone()),
        }
    }
    // Frame counters change every second; rebuild only for real changes.
    if next == s.sources {
        return;
    }
    s.scene = scene::arrange(&next, STAGE_ASPECT);
    s.sources = next;
    s.shown = Vec::new();
    let empty = vec![slint::Image::default(); s.scene.devices.len()];
    s.pictures.set_vec(empty);
    let devices: Vec<StageDevice> = s
        .scene
        .devices
        .iter()
        .map(|d| StageDevice {
            id: d.device.as_str().into(),
            caption: d.caption,
            name: d.name.as_str().into(),
            x: d.x,
            y: d.y,
            w: d.w,
            h: d.h,
            online: d.online,
            label: d.label,
            own: s.owns.contains_key(&d.device),
        })
        .collect();
    let ui = ctx.ui();
    let g = ui.global::<Lighting>();
    g.set_scene_width(s.scene.w.max(1.0));
    g.set_scene_height(s.scene.h.max(1.0));
    g.set_pictures(s.pictures.clone().into());
    g.set_devices(ModelRc::new(VecModel::from(devices)));
    drop(s);
    for id in unknown {
        load_places(ctx, state, id);
    }
}

/// Asks where the LEDs of a device are, so the preview can match them.
fn load_places(ctx: &Ctx, state: &Shared, id: String) {
    let state = state.clone();
    let params = json!({ "id": id });
    ctx.call("devices.layout", params, move |ctx, reply| {
        // An older service does not know this; then the order of the LEDs counts.
        let Some(layout) = reply
            .ok()
            .and_then(|l| serde_json::from_value::<LedLayout>(l).ok())
        else {
            return;
        };
        let places = (0..layout.len()).filter_map(|i| layout.normalized_pos(i));
        state.borrow_mut().places.insert(id, places.collect());
        show_devices(ctx, &state, &ctx.slice("devices"));
    });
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

fn wave_image(matrix: Matrix, colors: [Rgb; 2], seconds: f32) -> slint::Image {
    let mut lights = Canvas::new(matrix.columns, matrix.rows);
    matrix::wave(colors, seconds, &mut lights);
    matrix.image(&lights)
}

/// A made-up picture for the screen effect: an evening sky with a sun that
/// moves slowly. The service uses the real screen; this never leaves the window.
fn demo_screen(screen: &ScreenHandle, seconds: f32) {
    const SIZE: (usize, usize) = (32, 12);
    let sun = 0.5 + 0.4 * (seconds * 0.5).sin();
    let pixels = (0..SIZE.0 * SIZE.1).map(|i| {
        let x = (i % SIZE.0) as f32 / SIZE.0 as f32;
        let y = (i / SIZE.0) as f32 / SIZE.1 as f32;
        let sky = Rgb::new(40, 50, 150).lerp(Rgb::new(235, 90, 60), y);
        let near = 1.0 - ((x - sun) * 2.6).hypot(y - 0.7) / 0.6;
        sky.lerp(Rgb::new(255, 205, 90), near.clamp(0.0, 1.0))
    });
    *screen.lock().unwrap_or_else(|e| e.into_inner()) = ScreenFrame {
        width: SIZE.0,
        height: SIZE.1,
        pixels: pixels.collect(),
    };
}

/// Replaces the rows in place, so the tile below the pointer stays the same
/// element.
fn set_rows(model: &VecModel<EffectTile>, rows: Vec<EffectTile>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        model.set_row_data(i, row);
    }
}

fn show_tiles(s: &mut State) {
    for i in 0..s.tiles.len() {
        let wanted = s.wanted(s.tiles[i].name);
        if let Some(spec) = wanted.filter(|spec| *spec != s.tiles[i].spec) {
            s.tiles[i].effect = spec.build_with(&s.context);
            s.tiles[i].spec = spec;
        }
    }
    let active = s.spec.name();
    let pictures = s.tile_model.iter().map(|row| row.preview);
    let pictures: Vec<_> = pictures.collect();
    let rows = s.tiles.iter().enumerate().map(|(i, tile)| EffectTile {
        name: tile.name.into(),
        label: label(tile.name).into(),
        hint: "".into(),
        preview: pictures.get(i).cloned().unwrap_or_default(),
        active: tile.name == active,
    });
    set_rows(&s.tile_model, rows.collect());
}

/// The next picture of every effect tile. Tiles without a change cost nothing.
fn play_tiles(s: &mut State, at: Duration, matrix: Matrix) {
    let resized = s.matrix != matrix;
    s.matrix = matrix;
    demo_screen(&s.screen, at.as_secs_f32());
    // The effect that runs is shown as it runs.
    let live = live::picture();
    let running = live.as_ref().filter(|_| s.spec == s.main);
    let running = running.map(|picture| {
        let mut lights = Canvas::new(matrix.columns, matrix.rows);
        for (column, row) in (0..matrix.rows).flat_map(|r| (0..matrix.columns).map(move |c| (c, r)))
        {
            let (x, y) = matrix.place(column, row);
            lights.set(column, row, picture.main.sample(x, y));
        }
        lights
    });
    drop(live);
    let active = s.spec.name();
    for (i, tile) in s.tiles.iter_mut().enumerate() {
        let lights = match &running {
            Some(running) if tile.name == active => running.clone(),
            _ => {
                let mut lights = Canvas::new(matrix.columns, matrix.rows);
                tile.effect.render(at, &mut lights);
                lights
            }
        };
        if lights == tile.lights && !resized {
            continue;
        }
        if let Some(mut row) = s.tile_model.row_data(i) {
            row.preview = matrix.image(&lights);
            s.tile_model.set_row_data(i, row);
        }
        tile.lights = lights;
    }
    for (i, colors) in s.installed.iter().enumerate() {
        if let Some(mut row) = s.installed_model.row_data(i) {
            row.preview = match &running {
                Some(running) if row.active => matrix.image(running),
                _ => wave_image(matrix, *colors, at.as_secs_f32()),
            };
            s.installed_model.set_row_data(i, row);
        }
    }
}

/// One frame of the stage.
fn animate(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let minimized = ui.window().is_minimized() || !ui.window().is_visible();
    ctx.set_hidden(minimized);
    let layout = ctx.page() == 1 && ui.global::<crate::ui::Devices>().get_tab() == 1;
    live::want(!minimized && (ctx.page() == 0 || layout));
    if minimized || !matches!(ctx.page(), 0 | 1) {
        return;
    }
    let mut guard = state.borrow_mut();
    let s = &mut *guard;
    let at = s.started.elapsed();
    demo_audio(&s.audio, at.as_secs_f32());
    if ctx.page() == 1 {
        let g = ui.global::<crate::ui::Devices>();
        let scale = ui.window().scale_factor();
        let size = |v: f32| (v * scale).round() as usize;
        let (width, height) = (size(g.get_panel_width()), size(g.get_panel_height()));
        if g.get_tab() == 1 && width > 0 && height > 0 {
            // The page knows where a device is while it is moved. Those whose LEDs
            // are known have dots of their own on a dim panel.
            let places = g.get_places();
            let devices: Vec<Region> = places
                .iter()
                .filter(|d| d.dots.row_count() == 0)
                .map(|d| Region {
                    x: d.x,
                    y: d.y,
                    w: d.w,
                    h: d.h,
                })
                .collect();
            let matrix = Matrix::wide(width, height, scale);
            let live = live::picture();
            if live.is_none() {
                s.effect.render(at, &mut s.canvas);
            }
            let (main, lively) = match &*live {
                Some(picture) => (&picture.main, picture.lively()),
                None => (&s.canvas, &s.canvas),
            };
            g.set_canvas(layout_panel(main, &matrix, &devices));
            g.set_desk_canvas(layout_panel(lively, &matrix, &devices));
            crate::devices::light_dots(&ui, main, lively, &live::frames());
        }
        return;
    }
    s.effect.render(at, &mut s.canvas);
    for run in &mut s.runs {
        run.effect.render(at, &mut run.canvas);
    }
    let g = ui.global::<Lighting>();
    let brightness = g.get_brightness();
    let find = |spec: &EffectSpec| {
        let run = s.runs.iter().find(|r| r.spec == *spec);
        run.map(|r| &r.canvas)
    };
    let live = live::frames();
    let colors: Vec<Vec<Rgb>> = s
        .scene
        .devices
        .iter()
        .map(|d| {
            // What the device shows; simulated only while the service does not say.
            let real = live.get(&d.device).and_then(|c| scene::real_colors(d, c));
            real.unwrap_or_else(|| {
                scene::colors(d, &s.canvas, s.owns.get(&d.device), find, brightness)
            })
        })
        .collect();
    drop(live);
    let pitch = (g.get_stage_pixel() * ui.window().scale_factor()).round() as usize;
    if pitch != s.pitch || s.shown.len() != colors.len() {
        s.pitch = pitch;
        s.shown.clear();
    }
    for (i, (device, colors)) in s.scene.devices.iter().zip(&colors).enumerate() {
        if s.shown.get(i) != Some(colors) {
            s.pictures
                .set_row_data(i, scene::picture(device, colors, pitch));
        }
    }
    s.shown = colors;
}

/// The effect on the layout page, dimmed where no device picks it up.
fn layout_panel(effect: &Canvas, matrix: &Matrix, devices: &[Region]) -> slint::Image {
    const DIM: f32 = 0.3;
    let mut panel = Canvas::new(matrix.columns, matrix.rows);
    for (column, row) in (0..matrix.rows).flat_map(|r| (0..matrix.columns).map(move |c| (c, r))) {
        let (x, y) = matrix.place(column, row);
        let inside = |r: &Region| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
        let light = effect.sample(x, y);
        let lit = devices.iter().any(inside);
        panel.set(
            column,
            row,
            if lit {
                light
            } else {
                Rgb::BLACK.lerp(light, DIM)
            },
        );
    }
    matrix.image(&panel)
}

/// One frame of the effect tiles.
fn animate_tiles(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let window = ui.window();
    if ctx.page() != 0 || window.is_minimized() || !window.is_visible() {
        return;
    }
    let scale = window.scale_factor();
    let width = (ui.global::<Lighting>().get_tile_width() * scale).round();
    if width < 1.0 {
        return;
    }
    let height = (width * TILE_SHAPE).round();
    let matrix = Matrix::new(width as usize, height as usize, scale);
    let mut state = state.borrow_mut();
    let at = state.started.elapsed();
    demo_audio(&state.audio, at.as_secs_f32());
    play_tiles(&mut state, at, matrix);
}

/// Sends a change of the effects; if it fails, the page returns to the state
/// of the service.
fn send(ctx: &Ctx, state: &Shared, method: &str, params: Value) {
    let state = state.clone();
    ctx.call(method, params, move |ctx, reply| match reply {
        Ok(_) | Err(CallError::Superseded) => {}
        Err(error) => {
            ctx.fail(&error);
            state.borrow_mut().edited = None;
            for slice in ["effect", "devices"] {
                on_slice(ctx, &state, slice, &ctx.slice(slice));
            }
        }
    });
}

/// Gives the target an effect, or with `None` takes its own one away. An
/// effect for all devices also replaces the ones that single devices have.
fn assign(ctx: &Ctx, state: &Shared, effect: Option<EffectSpec>, span: Span) {
    let everywhere = {
        let mut s = state.borrow_mut();
        let everywhere = s.target.is_none() && effect.is_some() && !s.owns.is_empty();
        if everywhere {
            s.owns.clear();
        }
        everywhere
    };
    let (method, params) = {
        let mut guard = state.borrow_mut();
        let s = &mut *guard;
        s.edited = Some(Instant::now());
        match (&s.target, effect) {
            (None, None) => return,
            (None, Some(effect)) => {
                let params = json!(effect);
                s.set_main(effect);
                ("effects.set", params)
            }
            (Some(target), effect) => {
                let mut params = json!({ "id": target.device, "effect": effect, "span": span });
                if let Some(zone) = &target.zone {
                    params["zone"] = json!(zone.name);
                    if effect.is_some() {
                        params["leds"] = json!(zone.leds);
                    }
                }
                targets::assign(&mut s.owns, target, effect, span);
                s.sync_runs();
                ("device_effects.set", params)
            }
        }
    };
    send(ctx, state, method, params);
    if everywhere {
        state.borrow_mut().sync_runs();
        send(ctx, state, "device_effects.clear", json!({}));
        show_target(ctx, state);
    }
}

/// Another effect for the target. It fills the device or zone, unless the user
/// already chose otherwise there.
fn pick(ctx: &Ctx, state: &Shared, spec: EffectSpec) {
    let span = {
        let mut s = state.borrow_mut();
        s.layer = 0;
        match targets::shown(&s.owns, &s.main, s.target.as_ref()) {
            (_, span, true) => span,
            _ => Span::Target,
        }
    };
    assign(ctx, state, Some(spec), span);
    show_target_change(ctx, state);
}

/// Changes the shown effect locally and in the daemon. A device that followed
/// the others gets its own copy, which keeps looking the same otherwise.
fn edit(ctx: &Ctx, state: &Shared, change: impl FnOnce(&mut EffectSpec)) {
    let (spec, span) = {
        let mut s = state.borrow_mut();
        change(&mut s.spec);
        let spec = s.spec.clone();
        s.remember(&spec);
        show_tiles(&mut s);
        let span = targets::shown(&s.owns, &s.main, s.target.as_ref()).1;
        (spec, span)
    };
    assign(ctx, state, Some(spec), span);
    show_spec(ctx, state);
    show_target(ctx, state);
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

/// Fastest speed the slider reaches, in repetitions per second.
const FASTEST: f64 = 2.0;

/// Speed as a share of the slider. Squared, because slow speeds need the finer
/// steps; the sign, which is the direction, is a switch of its own.
fn speed_share(speed: f64) -> f32 {
    ((speed.abs() / FASTEST).sqrt().min(1.0) * 100.0).round() as f32 / 100.0
}

/// Sets one field of `fields`, keeping the previous spec if it does not fit.
pub(crate) fn with_field(spec: &EffectSpec, key: &str, value: Value) -> Option<EffectSpec> {
    let mut object = serde_json::to_value(spec).ok()?;
    let speed = object.get("speed").and_then(Value::as_f64);
    let (key, value) = match (key, speed) {
        ("speed", Some(old)) => {
            let share = value.as_f64()?;
            (key, json!((share * share * FASTEST).copysign(old)))
        }
        (REVERSE, Some(old)) => {
            let sign = if value.as_bool()? { -1.0 } else { 1.0 };
            ("speed", json!(old.abs() * sign))
        }
        _ => (key, value),
    };
    let slot = match key.strip_prefix("param:") {
        Some(name) => object.get_mut("parameters")?.get_mut(name)?,
        None => object.get_mut(key)?,
    };
    // Package parameters are numbers; a colour is one as 0xRRGGBB.
    let packed = key
        .starts_with("param:")
        .then(|| serde_json::from_value::<Rgb>(value.clone()).ok())
        .flatten()
        .map(|c| json!(u32::from_be_bytes([0, c.r, c.g, c.b])));
    let value = packed.unwrap_or(value);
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
        (_, "speed") => ("lighting.f.speed", 0.0, 1.0, 0.01),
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
        "speed" | "width" | "density" => format!("{:.0} %", v * 100.0),
        "sensitivity" | "saturation" => format!("{v:.1}×"),
        _ => format!("{v:.1}"),
    }
}

/// Key of the direction switch; the service knows only a signed speed.
const REVERSE: &str = "reverse";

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
            let speed = key == "speed";
            let shown = if speed { speed_share(v) } else { v as f32 };
            out.push(Field {
                key: key.into(),
                label: t(label).into(),
                value: shown,
                minimum: min,
                maximum: max,
                step,
                text: number_text(key, shown).into(),
                ..Field::default()
            });
            if speed {
                out.push(Field {
                    key: REVERSE.into(),
                    label: t("lighting.f.reverse").into(),
                    is_switch: true,
                    on: v.is_sign_negative(),
                    ..Field::default()
                });
            }
        }
    }
    out
}

/// The controls an installed effect declares in its package. Whole numbers up
/// to 0xFFFFFF are colours, those up to 1 are switches, all else are sliders.
fn package_fields(spec: &EffectSpec, status: &Value) -> Vec<Field> {
    let EffectSpec::Marketplace { id, parameters, .. } = spec else {
        return Vec::new();
    };
    let Some(package) = status["packages"]["installed"]
        .as_array()
        .and_then(|list| list.iter().find(|p| p["id"].as_str() == Some(id)))
    else {
        return Vec::new();
    };
    package["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let key = p["key"].as_str()?;
            let number = |name: &str| p[name].as_f64().map(|v| v as f32);
            let value = parameters.get(key).map(|v| *v as f32);
            let value = value.or_else(|| number("missing").or_else(|| number("default")))?;
            let (minimum, maximum) = (number("min")?, number("max")?);
            let step = number("step").unwrap_or(0.01);
            let whole = minimum == 0.0 && step == 1.0;
            let [_, r, g, b] = (value as u32).to_be_bytes();
            Some(Field {
                key: format!("param:{key}").into(),
                label: p["label"].as_str().unwrap_or(key).into(),
                is_color: whole && maximum == 16_777_215.0,
                is_switch: whole && maximum == 1.0,
                on: value >= 0.5,
                color: color(Rgb::new(r, g, b)),
                value,
                minimum,
                maximum,
                step,
                text: format!("{value:.2}").into(),
            })
        })
        .collect()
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

/// Effects that show the same colour everywhere at any one time.
const UNIFORM: [&str; 4] = ["solid", "breathing", "color_cycle", "audio_pulse"];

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
    g.set_can_flow(!UNIFORM.contains(&name));
    let EffectSpec::Layers { layers } = &s.spec else {
        g.set_layered(false);
        let mut shown = fields(&s.spec);
        shown.extend(package_fields(&s.spec, &ctx.slice("marketplace")));
        update_fields(&s.fields, shown);
        show_sets(ctx, &s);
        return;
    };
    show_sets(ctx, &s);
    let index = s.layer.min(layers.len().saturating_sub(1));
    let rows: Vec<LayerRow> = layers
        .iter()
        .map(|l| LayerRow {
            label: label(l.effect.name()).into(),
            blend: "".into(),
        })
        .collect();
    g.set_layers(ModelRc::new(VecModel::from(rows)));
    g.set_layer(index as i32);
    if let Some(layer) = layers.get(index) {
        g.set_layer_effects(strings(layer_effects().map(label)));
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
        g.set_blends(strings(BlendMode::ALL.iter().map(blend_key)));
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
    fn typed_colour_codes_are_taken_when_complete() {
        let code = parse_hex(" #4400B9 ").unwrap();
        assert_eq!((code.red(), code.green(), code.blue()), (0x44, 0, 0xb9));
        assert_eq!(parse_hex("4400b9"), Some(code));
        for text in ["", "#4400b", "#4400b90", "#44g0b9", "+400b9"] {
            assert_eq!(parse_hex(text), None, "{text}");
        }
    }

    #[test]
    fn uniform_effects_exist() {
        assert!(UNIFORM.iter().all(|n| EffectSpec::NAMES.contains(n)));
    }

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
        let sliders = package_fields(&spec, &status);
        assert_eq!(sliders.len(), 2);
        assert_eq!(
            (sliders[0].label.as_str(), sliders[0].maximum),
            ("Speed", 4.0)
        );
        let slower = with_field(&spec, &sliders[0].key, json!(0.5)).unwrap();
        assert_eq!(package_fields(&slower, &status)[0].value, 0.5);
        assert_eq!(installed_spec(&status, "comet"), None);
        let shown = installed_effects(&status);
        assert_eq!(shown.len(), 1, "disabled packages cannot be selected");
        assert_eq!((shown[0].0, shown[0].1), ("aurora", "Aurora"));
        assert_eq!(shown[0].2[1], hex_color(Some("#40ffb0")));
    }

    #[test]
    fn saved_settings_belong_to_their_effect_and_can_be_taken_back() {
        let status = tests_status::status();
        let shown = installed_spec(&status, "aurora").unwrap();
        let mut mine = with_field(&shown, "param:speed", json!(2.5)).unwrap();
        if let EffectSpec::Marketplace {
            version,
            parameters,
            ..
        } = &mut mine
        {
            *version = "0.9.0".into();
            parameters.insert("retired".into(), 1.0);
        }
        let library = BTreeMap::from([
            ("Evening".to_owned(), mine.clone()),
            ("Standard".to_owned(), shown.clone()),
            (
                "Party".to_owned(),
                EffectSpec::default_for("solid").unwrap(),
            ),
        ]);
        let active = |spec: &EffectSpec| -> Vec<(String, bool)> {
            let sets = saved_sets(spec, &library, &status);
            sets.iter()
                .map(|s| (s.name.to_string(), s.active))
                .collect()
        };
        let sets = |evening, standard| {
            vec![
                ("Evening".to_owned(), evening),
                ("Standard".to_owned(), standard),
            ]
        };
        assert_eq!(active(&shown), sets(false, true));
        let mut next = shown.clone();
        take_settings(&mut next, &mine, &status);
        assert_eq!(active(&next), sets(true, false));
        assert_eq!(next, with_field(&shown, "param:speed", json!(2.5)).unwrap());
        assert!(active(&library["Party"]).is_empty());
    }

    #[test]
    fn a_set_from_before_a_setting_existed_keeps_its_look() {
        let mut status = tests_status::status();
        status["packages"]["installed"][0]["parameters"][0]["missing"] = json!(3.0);
        let shown = installed_spec(&status, "aurora").unwrap();
        let mut old = shown.clone();
        if let EffectSpec::Marketplace { parameters, .. } = &mut old {
            parameters.remove("speed");
        }
        let library = BTreeMap::from([("Old".to_owned(), old.clone())]);
        let mut next = shown.clone();
        take_settings(&mut next, &old, &status);
        assert_eq!(next, with_field(&shown, "param:speed", json!(3.0)).unwrap());
        assert!(saved_sets(&next, &library, &status)[0].active);
        assert!(!saved_sets(&shown, &library, &status)[0].active);
    }

    #[test]
    fn saved_colours_leave_out_those_that_are_switched_off() {
        let mut status = tests_status::status();
        let color = |key: &str, value: u32| json!({"key": key, "label": key, "min": 0, "max": 16777215, "default": value, "step": 1});
        status["packages"]["installed"][0]["parameters"] = json!([
            {"key": "extra", "label": "Extra", "min": 0, "max": 1, "default": 0.5, "step": 0.01},
            {"key": "speed", "label": "Speed", "min": 0, "max": 1, "default": 0, "step": 0.01},
            color("deep", 0x0011_2233), color("extra1", 0x00ff_0000), color("extra2", 0x0000_ff00),
        ]);
        status["packages"]["installed"][0]["presets"] = json!([
            {"name": "All", "values": {"extra": 0.5}},
            {"name": "Plain", "values": {"extra": 0}},
        ]);
        let shown = installed_spec(&status, "aurora").unwrap();
        let sets = saved_sets(&shown, &BTreeMap::new(), &status);
        let counts: Vec<_> = sets.iter().map(|s| s.colors.row_count()).collect();
        assert_eq!(counts, [3, 1]);
    }

    #[test]
    fn presets_of_an_effect_come_first_and_only_change_what_they_name() {
        let mut status = tests_status::status();
        status["packages"]["installed"][0]["presets"] =
            json!([{"name": "Calm", "values": {"speed": 0.5}}]);
        let shown = installed_spec(&status, "aurora").unwrap();
        let mine = with_field(&shown, "param:intensity", json!(0.3)).unwrap();
        let library = BTreeMap::from([("Calm".to_owned(), shown.clone())]);
        let sets = |spec: &EffectSpec| -> Vec<(bool, bool)> {
            let sets = saved_sets(spec, &library, &status);
            sets.iter().map(|s| (s.built_in, s.active)).collect()
        };
        assert_eq!(sets(&mine), [(true, false), (false, false)]);
        let mut next = mine.clone();
        // Settings an update added are not in the settings kept from before.
        if let EffectSpec::Marketplace { parameters, .. } = &mut next {
            parameters.remove("speed");
        }
        let (_, preset) = presets(&next, &status).remove(0);
        take_settings(&mut next, &preset, &status);
        assert_eq!(next, with_field(&mine, "param:speed", json!(0.5)).unwrap());
        assert_eq!(sets(&next), [(true, true), (false, false)]);
    }

    #[test]
    fn whole_number_parameters_become_colours_and_switches() {
        let mut status = tests_status::status();
        status["packages"]["installed"][0]["parameters"] = json!([
            {"key": "speed", "label": "Tint", "min": 0, "max": 16777215, "default": 0xffa000, "step": 1},
            {"key": "intensity", "label": "Ripple", "min": 0, "max": 1, "default": 0, "step": 1},
        ]);
        let spec = installed_spec(&status, "aurora").unwrap();
        let shown = package_fields(&spec, &status);
        assert!(shown[0].is_color && !shown[0].is_switch);
        assert_eq!(shown[0].color, color(Rgb::new(0xff, 0xa0, 0)));
        assert!(shown[1].is_switch && !shown[1].is_color);
        let teal = Rgb::new(0, 0xc8, 0xa0);
        let next = with_field(&spec, &shown[0].key, json!(teal)).unwrap();
        next.validate().unwrap();
        assert_eq!(package_fields(&next, &status)[0].color, color(teal));
        let on = with_field(&spec, &shown[1].key, json!(1.0)).unwrap();
        assert_eq!(package_fields(&on, &status)[1].value, 1.0);
    }

    #[test]
    fn every_effect_parameter_has_a_control_inside_the_daemon_limits() {
        for name in EffectSpec::NAMES.iter().filter(|n| **n != "layers") {
            let spec = EffectSpec::default_for(name).unwrap();
            let object = serde_json::to_value(&spec).unwrap();
            let shown = fields(&spec);
            let values = shown.iter().filter(|f| !f.is_switch).count();
            assert_eq!(values, object.as_object().unwrap().len() - 1, "{name}");
            for field in shown.iter().filter(|f| !f.is_color && !f.is_switch) {
                for v in [field.minimum, field.maximum] {
                    let next = with_field(&spec, &field.key, json!(v)).unwrap();
                    next.validate().unwrap();
                }
            }
        }
    }

    #[test]
    fn the_edited_layer_stays_the_same_after_a_swap() {
        assert_eq!([0, 1, 2, 3].map(|at| after_swap(at, 1, 2)), [0, 2, 1, 3]);
    }

    #[test]
    fn speed_and_direction_are_set_apart() {
        let spec = EffectSpec::default_for("rainbow_wave").unwrap();
        let shown = |spec: &EffectSpec| {
            let all = fields(spec);
            let find = |key| all.iter().find(|f| f.key == key).unwrap().clone();
            (find("speed").value, find(REVERSE).on)
        };
        let (share, reverse) = shown(&spec);
        assert!((0.2..0.5).contains(&share) && !reverse);
        let back = with_field(&spec, REVERSE, json!(true)).unwrap();
        assert_eq!(shown(&back), (share, true));
        let still = with_field(&back, "speed", json!(0.0)).unwrap();
        assert_eq!(
            shown(&still),
            (0.0, true),
            "standing still keeps the direction"
        );
        let fast = with_field(&still, "speed", json!(1.0)).unwrap();
        assert_eq!(shown(&fast), (1.0, true));
        assert_eq!(serde_json::to_value(&fast).unwrap()["speed"], json!(-2.0));
    }

    #[test]
    fn unknown_fields_leave_the_effect_unchanged() {
        let spec = EffectSpec::default_for("solid").unwrap();
        assert_eq!(with_field(&spec, "speed", json!(1.0)), None);
        assert_eq!(with_field(&spec, "color", json!("nonsense")), None);
    }
}
