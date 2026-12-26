//! Macros page: saved sequences, the step editor, running state, focus-scoped
//! recording and device macro keys. Global hotkeys and app rules belong to the
//! service and are not here.

use crate::ctx::{error_text, Ctx};
use crate::i18n::{t, tf};
use crate::lighting::{fields, update_fields, with_field};
use crate::ui::{Field, MacroRow, Macros, StepRow};
use freergb_control::{macro_key, MacroDefinition, MacroStep};
use freergb_core::Rgb;
use freergb_effects::EffectSpec;
use serde_json::{json, Value};
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

const PAGE: i32 = 5;
const MODIFIERS: [&str; 4] = ["ctrl", "alt", "shift", "meta"];
/// Keys a single "key" step may press.
const SINGLE_KEYS: [&str; 13] = [
    "enter",
    "escape",
    "tab",
    "space",
    "backspace",
    "up",
    "down",
    "left",
    "right",
    "media_play_pause",
    "volume_up",
    "volume_down",
    "volume_mute",
];
const STEP_TYPES: [(&str, &str); 9] = [
    ("color", "macros.steps.setColour"),
    ("brightness", "macros.steps.setBrightness"),
    ("effect", "macros.steps.setEffect"),
    ("delay", "macros.steps.wait"),
    ("text", "macros.steps.typeText"),
    ("key", "macros.steps.pressKey"),
    ("chord", "macros.steps.shortcut"),
    ("key_down", "macros.steps.keyDown"),
    ("key_up", "macros.steps.keyUp"),
];

/// Ordinary keys usable in a shortcut.
fn chord_keys() -> Vec<String> {
    ('a'..='z')
        .chain('0'..='9')
        .map(String::from)
        .chain(SINGLE_KEYS[..9].iter().map(|k| (*k).to_owned()))
        .collect()
}

/// Every key a press or release step may name.
fn press_keys() -> Vec<String> {
    let mut keys: Vec<String> = MODIFIERS.iter().map(|k| (*k).to_owned()).collect();
    keys.extend(chord_keys());
    keys.retain(|k| macro_key(k));
    keys
}

fn key_label(key: &str) -> String {
    match key {
        "media_play_pause" => t("macros.stepEditor.playPause"),
        "volume_up" => t("macros.stepEditor.volumeUp"),
        "volume_down" => t("macros.stepEditor.volumeDown"),
        "volume_mute" => t("macros.stepEditor.mute"),
        "enter" => t("macros.key.enter"),
        "space" => t("macros.key.space"),
        "backspace" => t("macros.key.backspace"),
        "escape" => "Esc".into(),
        "tab" => "Tab".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "ctrl" => "Ctrl".into(),
        "alt" => "Alt".into(),
        "shift" => "Shift".into(),
        "meta" if cfg!(windows) => "Win".into(),
        "meta" => "Super".into(),
        _ => key.to_uppercase(),
    }
}

/// Typing steps work on Windows only, and only once the user allowed them.
fn may_type(status: &Value) -> bool {
    cfg!(windows) && status["input_enabled"] == true
}

/// The recording vocabulary name of a Slint key event, if it has one.
fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let (c, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    let is = |key: Key| char::from(key) == c;
    let name = if is(Key::Control) || is(Key::ControlR) {
        "ctrl"
    } else if is(Key::Alt) {
        "alt"
    } else if is(Key::Shift) || is(Key::ShiftR) {
        "shift"
    } else if is(Key::Meta) || is(Key::MetaR) {
        "meta"
    } else if is(Key::Return) {
        "enter"
    } else if is(Key::Escape) {
        "escape"
    } else if is(Key::Tab) || is(Key::Backtab) {
        "tab"
    } else if is(Key::Backspace) {
        "backspace"
    } else if c == ' ' {
        "space"
    } else if is(Key::UpArrow) {
        "up"
    } else if is(Key::DownArrow) {
        "down"
    } else if is(Key::LeftArrow) {
        "left"
    } else if is(Key::RightArrow) {
        "right"
    } else {
        let c = c.to_ascii_lowercase().to_string();
        return macro_key(&c).then_some(c);
    };
    Some(name.to_owned())
}

fn blank_step(kind: &str) -> MacroStep {
    match kind {
        "brightness" => MacroStep::Brightness { value: 1.0 },
        "effect" => MacroStep::Effect {
            effect: EffectSpec::default_for("rainbow_wave").expect("known effect"),
        },
        "delay" => MacroStep::Delay { ms: 1000 },
        "text" => MacroStep::Text {
            text: "Text".into(),
        },
        "key" => MacroStep::Key {
            key: "enter".into(),
        },
        "chord" => MacroStep::Chord {
            keys: vec!["ctrl".into(), "c".into()],
        },
        "key_down" => MacroStep::KeyDown { key: "a".into() },
        "key_up" => MacroStep::KeyUp { key: "a".into() },
        _ => MacroStep::Color { color: Rgb::RED },
    }
}

fn new_definition() -> MacroDefinition {
    MacroDefinition {
        repeat: 1,
        steps: vec![blank_step("color")],
    }
}

/// Replaces the ordinary key or one modifier of a shortcut, modifiers first.
fn chord_with(keys: &[String], change: &str, on: bool) -> Vec<String> {
    let modifier = MODIFIERS.contains(&change);
    let mut next: Vec<String> = MODIFIERS
        .iter()
        .filter(|m| {
            if modifier && **m == change {
                on
            } else {
                keys.iter().any(|k| k == *m)
            }
        })
        .map(|m| (*m).to_owned())
        .collect();
    if modifier {
        next.extend(
            keys.iter()
                .find(|k| !MODIFIERS.contains(&k.as_str()))
                .cloned(),
        );
    } else {
        next.push(change.to_owned());
    }
    next
}

/// Effects offered for a step; layers and drawings cannot be made here.
fn step_effects() -> impl Iterator<Item = &'static str> {
    EffectSpec::NAMES
        .into_iter()
        .filter(|n| !["layers", "timeline"].contains(n))
}

fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

fn position(list: &[String], value: &str) -> i32 {
    list.iter()
        .position(|v| v == value)
        .map_or(-1, |i| i as i32)
}

fn step_row(step: &MacroStep, fields_model: &Rc<VecModel<Field>>) -> StepRow {
    let kind = serde_json::to_value(step)
        .ok()
        .and_then(|v| v["type"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let title = STEP_TYPES
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, key)| t(key))
        .unwrap_or_default();
    let mut row = StepRow {
        kind: kind.into(),
        title: title.into(),
        choice: -1,
        fields: ModelRc::from(fields_model.clone()),
        ..StepRow::default()
    };
    let mut extra = Vec::new();
    let choose = |row: &mut StepRow, list: Vec<String>, value: &str| {
        row.choice = position(&list, value);
        row.text = key_label(value).into();
        row.options = strings(list.iter().map(|k| key_label(k)));
    };
    match step {
        MacroStep::Delay { ms } => {
            row.number = *ms as f32;
            row.number_text = format!("{:.2} s", f64::from(*ms) / 1000.0).into();
        }
        MacroStep::Brightness { value } => {
            row.number = *value;
            row.number_text = format!("{:.0} %", value * 100.0).into();
        }
        MacroStep::Color { color } => {
            let [r, g, b] = color.to_array();
            row.color = slint::Color::from_rgb_u8(r, g, b);
        }
        MacroStep::Effect { effect } => {
            let names: Vec<&str> = step_effects().collect();
            row.choice = names
                .iter()
                .position(|n| *n == effect.name())
                .map_or(-1, |i| i as i32);
            row.text = t(&format!("effect.{}", effect.name())).into();
            row.options = strings(names.iter().map(|n| t(&format!("effect.{n}"))));
            extra = fields(effect);
        }
        MacroStep::Text { text } => row.text = text.as_str().into(),
        MacroStep::Key { key } => {
            choose(
                &mut row,
                SINGLE_KEYS.iter().map(|k| (*k).to_owned()).collect(),
                key,
            );
        }
        MacroStep::KeyDown { key } | MacroStep::KeyUp { key } => {
            choose(&mut row, press_keys(), key);
        }
        MacroStep::Chord { keys } => {
            let has = |m: &str| keys.iter().any(|k| k == m);
            (row.ctrl, row.alt, row.shift, row.meta) =
                (has("ctrl"), has("alt"), has("shift"), has("meta"));
            let main = keys
                .iter()
                .find(|k| !MODIFIERS.contains(&k.as_str()))
                .map_or("", String::as_str);
            choose(&mut row, chord_keys(), main);
        }
    }
    update_fields(fields_model, extra);
    row
}

struct Recording {
    session: String,
    started: Instant,
    heartbeat: Instant,
    text_mode: bool,
    held: BTreeSet<String>,
    events: usize,
}

struct State {
    /// Name of the saved macro being edited; `None` for a new one.
    selected: Option<String>,
    draft: MacroDefinition,
    dirty: bool,
    confirm_delete: bool,
    steps: Rc<VecModel<StepRow>>,
    fields: Vec<Rc<VecModel<Field>>>,
    recording: Option<Recording>,
    bindings: Vec<Value>,
    device_ids: Vec<String>,
    usages: Vec<u64>,
}

type Shared = Rc<RefCell<State>>;

impl State {
    fn open(&mut self, name: Option<String>, draft: MacroDefinition) {
        self.dirty = name.is_none();
        self.selected = name;
        self.draft = draft;
        self.confirm_delete = false;
        // New elements, so no control keeps the previous macro's value.
        self.steps.set_vec(Vec::new());
        self.fields.clear();
    }
}

fn saved(ctx: &Ctx, name: &str) -> Option<MacroDefinition> {
    serde_json::from_value(ctx.slice("macros").get(name)?.clone()).ok()
}

/// Why the draft cannot be saved; empty when it can.
fn problem(draft: &MacroDefinition, name: &str, selected: Option<&str>, library: &Value) -> String {
    if let Err(error) = draft.validate() {
        return error;
    }
    if Some(name) != selected && library.get(name).is_some() {
        return t("macros.nameTaken");
    }
    String::new()
}

/// Brings every part of the editor up to date.
fn show(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Macros>();
    let library = ctx.slice("macros");
    let status = ctx.slice("macro_status");
    let mut s = state.borrow_mut();
    let s = &mut *s;

    while s.fields.len() < s.draft.steps.len() {
        s.fields.push(Rc::default());
    }
    let rows: Vec<StepRow> = s
        .draft
        .steps
        .iter()
        .zip(&s.fields)
        .map(|(step, fields)| step_row(step, fields))
        .collect();
    let same = s.steps.row_count() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, r)| s.steps.row_data(i).is_some_and(|old| old.kind == r.kind));
    if same {
        for (i, row) in rows.into_iter().enumerate() {
            // Option lists are new models each time; compare what is visible.
            let changed = s.steps.row_data(i).is_some_and(|old| {
                let mut next = row.clone();
                next.options = old.options.clone();
                next != old
            });
            if changed {
                s.steps.set_row_data(i, row);
            }
        }
    } else {
        s.steps.set_vec(rows);
    }

    let running = status["running"].as_str().unwrap_or_default();
    let name = g.get_name().trim().to_owned();
    let problem = problem(&s.draft, &name, s.selected.as_deref(), &library);
    let stored = s.selected.is_some() && !s.dirty;
    g.set_title(s.selected.clone().unwrap_or_default().into());
    g.set_repeat(i32::from(s.draft.repeat));
    g.set_can_save(!stored && !name.is_empty() && problem.is_empty());
    g.set_problem(problem.into());
    g.set_saved(stored);
    let types = s.draft.needs_input();
    g.set_can_run(stored && running.is_empty() && (!types || may_type(&status)));
    g.set_blocked(if types && !cfg!(windows) {
        t("macros.input.windowsOnly").into()
    } else {
        "".into()
    });
    g.set_may_type_shown(types && cfg!(windows));
    g.set_may_type(status["input_enabled"] == true);
    g.set_can_delete(s.selected.is_some());
    g.set_confirm_delete(s.confirm_delete);
    g.set_running(running.into());
    g.set_error(status["error"].as_str().unwrap_or_default().into());
    g.set_recording(s.recording.is_some());
    if let Some(r) = &s.recording {
        g.set_record_summary(
            if r.text_mode {
                String::new()
            } else {
                tf("macros.recordedKeys", &[("n", &r.events.to_string())])
            }
            .into(),
        );
    }

    let items: Vec<MacroRow> = library
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, definition)| MacroRow {
            name: name.as_str().into(),
            detail: tf(
                "macros.stepCount",
                &[(
                    "n",
                    &definition["steps"]
                        .as_array()
                        .map_or(0, Vec::len)
                        .to_string(),
                )],
            )
            .into(),
            selected: s.selected.as_deref() == Some(name),
        })
        .collect();
    let names: Vec<String> = items.iter().map(|i| i.name.to_string()).collect();
    g.set_items(ModelRc::new(VecModel::from(items)));
    if names.len() != g.get_names().row_count()
        || g.get_names()
            .iter()
            .zip(&names)
            .any(|(a, b)| a != b.as_str())
    {
        g.set_names(strings(names));
        g.set_target(-1);
    }
}

fn show_device_keys(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Macros>();
    let value = ctx.slice("macro_device_keys");
    let devices = value["devices"].as_array().cloned().unwrap_or_default();
    let mut s = state.borrow_mut();
    let ids: Vec<String> = devices
        .iter()
        .filter_map(|d| Some(d["id"].as_str()?.to_owned()))
        .collect();
    if ids != s.device_ids {
        s.device_ids = ids;
        g.set_devices(strings(devices.iter().map(|d| {
            d["name"]
                .as_str()
                .or_else(|| d["id"].as_str())
                .unwrap_or_default()
                .to_owned()
        })));
        g.set_device(-1);
    }
    let device = usize::try_from(g.get_device())
        .ok()
        .and_then(|i| devices.get(i));
    // F6-F10 only (HID usages 0x3f-0x43), and only the keys the device maps.
    let usages: Vec<u64> = (63..=67)
        .filter(|u| device.is_some_and(|d| d["keys"].get(u.to_string()).is_some()))
        .collect();
    if usages != s.usages {
        g.set_keys(strings(usages.iter().map(|u| format!("F{}", u - 57))));
        g.set_key(-1);
        s.usages = usages;
    }
    s.bindings = value["bindings"].as_array().cloned().unwrap_or_default();
    g.set_bindings(strings(
        s.bindings.iter().map(|b| binding_label(b, &devices)),
    ));
    g.set_keys_enabled(value["enabled"] == true);
}

fn binding_label(binding: &Value, devices: &[Value]) -> String {
    let id = binding["device_id"].as_str().unwrap_or_default();
    let device = devices
        .iter()
        .find(|d| d["id"] == id)
        .and_then(|d| d["name"].as_str())
        .unwrap_or(id);
    let key = binding["usage"].as_u64().unwrap_or(57).saturating_sub(57);
    format!(
        "{device} · F{key} → {}",
        binding["macro_name"].as_str().unwrap_or_default()
    )
}

/// Applies a local edit to the draft.
fn edit(ctx: &Ctx, state: &Shared, change: impl FnOnce(&mut MacroDefinition)) {
    {
        let mut s = state.borrow_mut();
        change(&mut s.draft);
        s.dirty = true;
        s.confirm_delete = false;
    }
    show(ctx, state);
}

/// An edit that moves steps around, so their controls are built anew.
fn restructure(ctx: &Ctx, state: &Shared, change: impl FnOnce(&mut Vec<MacroStep>)) {
    {
        let mut s = state.borrow_mut();
        s.steps.set_vec(Vec::new());
        s.fields.clear();
    }
    edit(ctx, state, |d| change(&mut d.steps));
}

fn edit_step(ctx: &Ctx, state: &Shared, i: i32, change: impl FnOnce(&mut MacroStep)) {
    edit(ctx, state, |d| {
        if let Some(step) = usize::try_from(i).ok().and_then(|i| d.steps.get_mut(i)) {
            change(step);
        }
    });
}

fn record_send(ctx: &Ctx, session: &str, event: Value) {
    ctx.act(
        "macros.record.event",
        json!({ "session": session, "event": event }),
        "",
    );
}

/// Ends the recording; a kept one becomes an unsaved draft.
fn record_end(ctx: &Ctx, state: &Shared, keep: bool, notice: Option<&str>) {
    let Some(recording) = state.borrow_mut().recording.take() else {
        return;
    };
    let ui = ctx.ui();
    let g = ui.global::<Macros>();
    let typed = g.get_recorded_text();
    g.set_recorded_text("".into());
    if keep && recording.text_mode && !typed.is_empty() {
        record_send(
            ctx,
            &recording.session,
            json!({ "type": "text", "text": typed.as_str() }),
        );
    }
    let state_after = state.clone();
    ctx.call(
        "macros.record.stop",
        json!({ "session": recording.session, "discard": !keep }),
        move |ctx, reply| {
            if !keep {
                return;
            }
            let draft = reply.map_err(|e| error_text(&e)).and_then(|v| {
                serde_json::from_value::<MacroDefinition>(v).map_err(|e| e.to_string())
            });
            match draft {
                Ok(draft) => {
                    state_after.borrow_mut().open(None, draft);
                    ctx.ui().global::<Macros>().set_name("".into());
                    show(ctx, &state_after);
                }
                Err(error) => ctx.toast_error(&error),
            }
        },
    );
    if let Some(key) = notice {
        ctx.toast_error(&t(key));
    }
    show(ctx, state);
}

/// Keeps a running recording alive, or ends it when it may no longer run.
fn record_tick(ctx: &Ctx, state: &Shared) {
    let (session, started, heartbeat) = match &state.borrow().recording {
        Some(r) => (r.session.clone(), r.started, r.heartbeat),
        None => return,
    };
    if ctx.page() != PAGE {
        record_end(ctx, state, false, None);
    } else if started.elapsed() >= Duration::from_secs(30)
        || (started.elapsed() >= Duration::from_secs(3)
            && ctx.slice("macro_status")["recording"] != true)
    {
        record_end(
            ctx,
            state,
            false,
            Some("macros.recordingPanel.recordingEndedTheUnsavedBufferWasDiscarded"),
        );
    } else if heartbeat.elapsed() >= Duration::from_millis(500) {
        if let Some(r) = &mut state.borrow_mut().recording {
            r.heartbeat = Instant::now();
        }
        record_send(ctx, &session, json!({ "type": "heartbeat" }));
    }
}

fn record_key(ctx: &Ctx, state: &Shared, text: &str, pressed: bool) {
    let Some(key) = key_name(text) else {
        return;
    };
    let session = {
        let mut s = state.borrow_mut();
        let Some(r) = &mut s.recording else {
            return;
        };
        // Autorepeat and releases without a press would end the recording.
        let changed = if pressed {
            r.held.insert(key.clone())
        } else {
            r.held.remove(&key)
        };
        if !changed {
            return;
        }
        if pressed {
            r.events += 1;
        }
        r.session.clone()
    };
    let kind = if pressed { "key_down" } else { "key_up" };
    record_send(ctx, &session, json!({ "type": kind, "key": key }));
    show(ctx, state);
}

fn run(ctx: &Ctx, name: &str) {
    let types = serde_json::from_value::<MacroDefinition>(ctx.slice("macros")[name].clone())
        .is_ok_and(|definition| definition.needs_input());
    if types && !cfg!(windows) {
        return ctx.toast_error(&t("macros.input.windowsOnly"));
    }
    if types && !may_type(&ctx.slice("macro_status")) {
        // The editor holds the switch.
        ctx.ui().global::<Macros>().invoke_select(name.into());
        return;
    }
    ctx.act(
        "macros.run",
        json!({ "name": name }),
        tf("macros.macrosView.runningValue", &[("p0", name)]),
    );
}

pub fn init(ctx: &Ctx) {
    let state: Shared = Rc::new(RefCell::new(State {
        selected: None,
        draft: new_definition(),
        dirty: false,
        confirm_delete: false,
        steps: Rc::default(),
        fields: Vec::new(),
        recording: None,
        bindings: Vec::new(),
        device_ids: Vec::new(),
        usages: Vec::new(),
    }));
    let ui = ctx.ui();
    let g = ui.global::<Macros>();
    g.set_steps(ModelRc::from(state.borrow().steps.clone()));

    macro_rules! handler {
        (|$ctx:ident, $state:ident $(, $arg:ident)*| $body:expr) => {{
            let ($ctx, $state) = (ctx.clone(), state.clone());
            move |$($arg),*| { let ($ctx, $state) = (&$ctx, &$state); $body }
        }};
    }

    g.on_new_macro(handler!(|ctx, state| {
        state.borrow_mut().open(None, new_definition());
        ctx.ui().global::<Macros>().set_name("".into());
        show(ctx, state);
    }));
    g.on_select(handler!(|ctx, state, name| {
        if let Some(definition) = saved(ctx, &name) {
            state.borrow_mut().open(Some(name.to_string()), definition);
            ctx.ui().global::<Macros>().set_name(name);
            show(ctx, state);
        }
    }));
    let c = ctx.clone();
    g.on_run(move |name| run(&c, &name));
    let c = ctx.clone();
    g.on_stop(move || {
        c.act(
            "macros.cancel",
            Value::Null,
            t("macros.macrosView.macroStopped"),
        )
    });
    g.on_name_edited(handler!(|ctx, state, _name| {
        state.borrow_mut().dirty = true;
        show(ctx, state);
    }));
    g.on_set_repeat(handler!(|ctx, state, n| {
        edit(ctx, state, |d| d.repeat = n.clamp(1, 20) as u16);
    }));
    g.on_add_step(handler!(|ctx, state| {
        let at = ctx.ui().global::<Macros>().get_add_type();
        if let Some((kind, _)) = usize::try_from(at).ok().and_then(|i| STEP_TYPES.get(i)) {
            restructure(ctx, state, |steps| steps.push(blank_step(kind)));
        }
    }));
    g.on_move_step(handler!(|ctx, state, i, by| {
        restructure(ctx, state, |steps| {
            let (from, to) = (i as usize, (i + by).max(0) as usize);
            if from < steps.len() && to < steps.len() {
                steps.swap(from, to);
            }
        });
    }));
    g.on_remove_step(handler!(|ctx, state, i| {
        restructure(ctx, state, |steps| {
            if (i as usize) < steps.len() {
                steps.remove(i as usize);
            }
        });
    }));
    g.on_set_number(handler!(|ctx, state, i, v| {
        edit_step(ctx, state, i, |step| match step {
            MacroStep::Delay { ms } => *ms = v.round().clamp(0.0, 10_000.0) as u32,
            MacroStep::Brightness { value } => *value = (v * 100.0).round() / 100.0,
            _ => {}
        });
    }));
    g.on_set_color(handler!(|ctx, state, i, c| {
        edit_step(ctx, state, i, |step| {
            if let MacroStep::Color { color } = step {
                *color = Rgb::new(c.red(), c.green(), c.blue());
            }
        });
    }));
    g.on_set_text(handler!(|ctx, state, i, v| {
        edit_step(ctx, state, i, |step| {
            if let MacroStep::Text { text } = step {
                *text = v.to_string();
            }
        });
    }));
    g.on_set_choice(handler!(|ctx, state, i, choice| {
        let Ok(at) = usize::try_from(choice) else {
            return;
        };
        edit_step(ctx, state, i, |step| match step {
            MacroStep::Effect { effect } => {
                if let Some(next) = step_effects().nth(at).and_then(EffectSpec::default_for) {
                    *effect = next;
                }
            }
            MacroStep::Key { key } => {
                if let Some(k) = SINGLE_KEYS.get(at) {
                    *key = (*k).to_owned();
                }
            }
            MacroStep::KeyDown { key } | MacroStep::KeyUp { key } => {
                if let Some(k) = press_keys().get(at) {
                    key.clone_from(k);
                }
            }
            MacroStep::Chord { keys } => {
                if let Some(k) = chord_keys().get(at) {
                    *keys = chord_with(keys, k, true);
                }
            }
            _ => {}
        });
    }));
    g.on_set_modifier(handler!(|ctx, state, i, modifier, on| {
        edit_step(ctx, state, i, |step| {
            if let MacroStep::Chord { keys } = step {
                *keys = chord_with(keys, &modifier, on);
            }
        });
    }));
    let effect_field = |ctx: &Ctx, state: &Shared, i: i32, key: &str, value: Value| {
        edit_step(ctx, state, i, |step| {
            if let MacroStep::Effect { effect } = step {
                if let Some(next) = with_field(effect, key, value) {
                    *effect = next;
                }
            }
        });
    };
    g.on_set_field(handler!(|ctx, state, i, key, v| {
        effect_field(ctx, state, i, &key, json!(v));
    }));
    g.on_set_field_flag(handler!(|ctx, state, i, key, on| {
        effect_field(ctx, state, i, &key, json!(on));
    }));
    g.on_set_field_color(handler!(|ctx, state, i, key, c| {
        let rgb = Rgb::new(c.red(), c.green(), c.blue());
        effect_field(ctx, state, i, &key, json!(rgb));
    }));

    g.on_save(handler!(|ctx, state| {
        let name = ctx.ui().global::<Macros>().get_name().trim().to_owned();
        let definition = state.borrow().draft.clone();
        if name.is_empty() || definition.validate().is_err() {
            return;
        }
        let state = state.clone();
        ctx.call(
            "macros.save",
            json!({ "name": name, "definition": definition }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    {
                        let mut s = state.borrow_mut();
                        s.selected = Some(name.clone());
                        s.dirty = false;
                    }
                    ctx.ui().global::<Macros>().set_name(name.as_str().into());
                    ctx.toast(&t("macros.macrosView.macroSaved"));
                    show(ctx, &state);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    }));
    g.on_allow_typing(handler!(|ctx, state, on| {
        let state = state.clone();
        ctx.call(
            "macros.input.enable",
            json!({ "enabled": on }),
            move |ctx, reply| {
                if let Err(error) = reply {
                    ctx.fail(&error);
                    show(ctx, &state);
                }
            },
        );
    }));
    g.on_run_selected(handler!(|ctx, state| {
        let selected = state.borrow().selected.clone();
        if let Some(name) = selected {
            run(ctx, &name);
        }
    }));
    g.on_delete(handler!(|ctx, state| {
        let name = {
            let mut s = state.borrow_mut();
            // The first press only asks for confirmation.
            if !std::mem::replace(&mut s.confirm_delete, true) {
                None
            } else {
                s.selected.clone()
            }
        };
        let Some(name) = name else {
            show(ctx, state);
            return;
        };
        let state = state.clone();
        ctx.call(
            "macros.delete",
            json!({ "name": name }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    state.borrow_mut().open(None, new_definition());
                    ctx.ui().global::<Macros>().set_name("".into());
                    ctx.toast(&t("macros.macrosView.macroDeleted"));
                    show(ctx, &state);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    }));

    g.on_set_tab(handler!(|ctx, state, _tab| {
        record_end(ctx, state, false, None);
    }));
    g.on_record(handler!(|ctx, state| {
        if state.borrow().recording.is_some() {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session = format!("slint-{}-{nanos}", std::process::id());
        let text_mode = ctx.ui().global::<Macros>().get_record_text();
        let state = state.clone();
        ctx.call(
            "macros.record.start",
            json!({ "session": session }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    state.borrow_mut().recording = Some(Recording {
                        session,
                        started: Instant::now(),
                        heartbeat: Instant::now(),
                        text_mode,
                        held: BTreeSet::new(),
                        events: 0,
                    });
                    show(ctx, &state);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    }));
    g.on_record_stop(handler!(|ctx, state| record_end(ctx, state, true, None)));
    g.on_record_discard(handler!(|ctx, state| {
        record_end(
            ctx,
            state,
            false,
            Some("macros.recordingPanel.recordingDiscardedAfterFocusLoss"),
        );
    }));
    g.on_record_key(handler!(|ctx, state, text, pressed| {
        record_key(ctx, state, &text, pressed);
    }));

    g.on_pick_device(handler!(|ctx, state, _i| show_device_keys(ctx, state)));
    let save_bindings = |ctx: &Ctx, state: &Shared, bindings: Vec<Value>| {
        let state = state.clone();
        ctx.call(
            "macros.device_keys.save",
            json!({ "bindings": bindings }),
            move |ctx, reply| {
                if let Err(error) = reply {
                    ctx.fail(&error);
                    show_device_keys(ctx, &state);
                }
            },
        );
    };
    g.on_assign(handler!(|ctx, state| {
        let ui = ctx.ui();
        let g = ui.global::<Macros>();
        let pick = |list: i32| usize::try_from(list).ok();
        let mut s = state.borrow_mut();
        let device = pick(g.get_device()).and_then(|i| s.device_ids.get(i).cloned());
        let usage = pick(g.get_key()).and_then(|i| s.usages.get(i).copied());
        let name = pick(g.get_target()).and_then(|i| g.get_names().row_data(i));
        let (Some(device), Some(usage), Some(name)) = (device, usage, name) else {
            return;
        };
        let mut next = std::mem::take(&mut s.bindings);
        next.retain(|b| !(b["device_id"] == device.as_str() && b["usage"] == usage));
        next.push(json!({ "device_id": device, "usage": usage, "macro_name": name.as_str() }));
        drop(s);
        save_bindings(ctx, state, next);
    }));
    g.on_unassign(handler!(|ctx, state, i| {
        let mut next = state.borrow().bindings.clone();
        if (i as usize) < next.len() {
            next.remove(i as usize);
            save_bindings(ctx, state, next);
        }
    }));
    g.on_set_keys_enabled(handler!(|ctx, state, on| {
        let state = state.clone();
        ctx.call(
            "macros.device_keys.enable",
            json!({ "enabled": on }),
            move |ctx, reply| {
                if let Err(error) = reply {
                    ctx.fail(&error);
                    show_device_keys(ctx, &state);
                }
            },
        );
    }));

    let relabel = {
        let g_types = || strings(STEP_TYPES.iter().map(|(_, key)| t(key)));
        g.set_step_types(g_types());
        g_types
    };
    let timer = slint::Timer::default();
    let (c, s) = (ctx.clone(), state.clone());
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || record_tick(&c, &s),
    );
    // Runs for the lifetime of the window.
    std::mem::forget(timer);

    ctx.on_slice(move |ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Macros>();
        match slice {
            "connection" => {
                g.set_connected(value["connected"] == true);
                if value["connected"] != true {
                    record_end(ctx, &state, false, None);
                }
            }
            "macros" if !value.is_null() => {
                follow_library(ctx, &state, value);
                show(ctx, &state);
            }
            "macro_status" => {
                // Also re-sent on a language change.
                g.set_step_types(relabel());
                show(ctx, &state);
            }
            "macro_device_keys" => show_device_keys(ctx, &state),
            _ => {}
        }
    });
}

/// Takes over changes of the library unless the user is editing.
fn follow_library(ctx: &Ctx, state: &Shared, library: &Value) {
    let current = state.borrow().selected.clone();
    if state.borrow().dirty {
        return;
    }
    let name = current
        .clone()
        .filter(|n| library.get(n).is_some())
        .or_else(|| library.as_object()?.keys().next().cloned());
    let (name, definition) = match name.and_then(|n| Some((n.clone(), saved(ctx, &n)?))) {
        Some((n, d)) => (Some(n), d),
        None if current.is_some() => (None, new_definition()),
        None => return,
    };
    let same = {
        let s = state.borrow();
        s.selected == name && json!(s.draft) == json!(definition)
    };
    if !same {
        ctx.ui()
            .global::<Macros>()
            .set_name(name.clone().unwrap_or_default().into());
        state.borrow_mut().open(name, definition);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_type_starts_valid_and_covers_the_model() {
        for (kind, _) in STEP_TYPES {
            let step = blank_step(kind);
            assert_eq!(serde_json::to_value(&step).unwrap()["type"], kind);
            if !matches!(kind, "key_down" | "key_up") {
                MacroDefinition {
                    repeat: 1,
                    steps: vec![step],
                }
                .validate()
                .unwrap();
            }
        }
    }

    #[test]
    fn offered_keys_are_accepted_by_the_service() {
        for key in SINGLE_KEYS {
            MacroDefinition {
                repeat: 1,
                steps: vec![MacroStep::Key { key: key.into() }],
            }
            .validate()
            .unwrap();
        }
        for key in chord_keys() {
            freergb_control::chord_plan(&["ctrl".into(), key]).unwrap();
        }
        assert!(press_keys().iter().all(|k| macro_key(k)));
    }

    #[test]
    fn shortcuts_keep_modifiers_first_and_one_key() {
        let keys = vec!["ctrl".to_owned(), "c".to_owned()];
        assert_eq!(chord_with(&keys, "shift", true), ["ctrl", "shift", "c"]);
        assert_eq!(chord_with(&keys, "ctrl", false), ["c"]);
        assert_eq!(chord_with(&keys, "v", true), ["ctrl", "v"]);
    }

    #[test]
    fn key_events_map_to_the_recording_vocabulary() {
        let of = |key: Key| key_name(&SharedString::from(key));
        assert_eq!(of(Key::Control).as_deref(), Some("ctrl"));
        assert_eq!(of(Key::Return).as_deref(), Some("enter"));
        assert_eq!(of(Key::UpArrow).as_deref(), Some("up"));
        assert_eq!(key_name("A").as_deref(), Some("a"));
        assert_eq!(key_name(" ").as_deref(), Some("space"));
        assert_eq!(key_name("!"), None);
        assert_eq!(key_name("ab"), None);
        assert_eq!(of(Key::F5), None);
    }

    #[test]
    fn the_reason_names_validation_errors_and_taken_names() {
        let library = json!({ "Movie": {} });
        let mut draft = new_definition();
        assert_eq!(problem(&draft, "New", None, &library), "");
        assert_eq!(problem(&draft, "Movie", Some("Movie"), &library), "");
        assert!(!problem(&draft, "Movie", None, &library).is_empty());
        draft.steps = vec![MacroStep::KeyDown { key: "a".into() }];
        assert_eq!(
            problem(&draft, "New", None, &library),
            "macro must release every held key"
        );
    }

    #[test]
    fn bindings_read_as_device_key_and_macro() {
        let devices = [json!({ "id": "kb", "name": "Keyboard" })];
        let binding = json!({ "device_id": "kb", "usage": 63, "macro_name": "Movie" });
        assert_eq!(binding_label(&binding, &devices), "Keyboard · F6 → Movie");
    }
}
