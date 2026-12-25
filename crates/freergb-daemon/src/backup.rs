//! All settings in one file (`backup.*`), and back again.
//!
//! The file is untrusted input: it is size-limited, parsed strictly and fully
//! validated before anything changes, and everything is applied through the same
//! checks as a manual change. What can act on its own never starts from a file:
//! cooling profiles are added without being activated, and global shortcuts and
//! application rules are switched off when the file touches them or macros.
//! Consent, fan unlocks, channel roles, file sensor paths, accounts and the
//! network source id are never written to the file.

use crate::api;
use crate::automation::{Binding as Hotkey, Rule};
use crate::cooling_profiles::{CoolingProfile, Document};
use crate::state::State;
use crate::{custom_effects, device_macros, layouts, lock, profiles, SharedEngine};
use freergb_control::{FanCurve, MacroDefinition};
use freergb_effects::{keyboard::ReactiveConfig, EffectSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "freergb.backup";
pub const VERSION: u32 = 1;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 256;
/// Previous values of the last load, next to the state file.
const RESTORE_FILE: &str = "restore-point.json";

/// Options of the window, carried for the GUI.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppOptions {
    pub language: Option<String>,
    pub theme: i32,
    pub automatic_updates: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Backup {
    pub schema: String,
    pub version: u32,
    pub app_version: String,
    /// Unix seconds.
    pub created: u64,
    pub os: String,
    pub state: Option<State>,
    pub profiles: BTreeMap<String, State>,
    pub layouts: BTreeMap<String, layouts::Placement>,
    pub effects: BTreeMap<String, EffectSpec>,
    pub keyboard: Option<ReactiveConfig>,
    pub screen: Option<freergb_screen::CaptureSettings>,
    pub cooling: Vec<Document>,
    pub curves: BTreeMap<String, FanCurve>,
    pub macros: BTreeMap<String, MacroDefinition>,
    pub device_macros: Option<Vec<device_macros::Binding>>,
    pub hotkeys: Option<Vec<Hotkey>>,
    pub app_rules: Option<Vec<Rule>>,
    pub headers: Option<crate::mainboard_rgb::Settings>,
    pub network: Option<Vec<Value>>,
    pub app: Option<AppOptions>,
}

/// What a load replaced, and which names it added.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RestorePoint {
    previous: Backup,
    profiles: Vec<String>,
    layouts: Vec<String>,
    effects: Vec<String>,
    cooling: Vec<String>,
    curves: Vec<String>,
    macros: Vec<String>,
}

fn request(engine: &SharedEngine, method: &str, params: Value) -> Result<Value, String> {
    let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
    let mut reply: Value =
        serde_json::from_str(&api::handle_line(engine, &line).line).map_err(|e| e.to_string())?;
    match reply.get("error") {
        Some(error) => Err(error["message"].as_str().unwrap_or("request failed").into()),
        None => Ok(reply["result"].take()),
    }
}

fn typed<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

struct Folders {
    config: PathBuf,
    profiles: PathBuf,
    layouts: PathBuf,
    effects: PathBuf,
}

fn folders(engine: &SharedEngine) -> Result<Folders, String> {
    let engine = lock(engine);
    let off = "settings are not saved (service runs with --no-state)";
    let profiles = engine.profiles_dir().ok_or(off)?.to_path_buf();
    Ok(Folders {
        config: profiles.parent().ok_or(off)?.to_path_buf(),
        layouts: engine.layouts_dir().ok_or(off)?,
        effects: engine.custom_effects_dir().ok_or(off)?,
        profiles,
    })
}

fn board(engine: &crate::engine::Engine) -> Option<String> {
    engine
        .mainboard
        .summary()
        .board
        .map(|b| format!("{} {}", b.manufacturer, b.product))
}

/// The running setup as a cooling profile, if there is anything in it.
fn current_cooling(engine: &mut crate::engine::Engine) -> Option<CoolingProfile> {
    let mut profile = engine.capture_profile().ok()?;
    let empty_value = |v: &Value, d: Value| *v == d;
    profile.assignments = profile.assignments.filter(|a| !a.is_empty());
    profile.curve_set = profile.curve_set.filter(|s| {
        !empty_value(
            &json!(s),
            json!(freergb_control::curves::CurveSet::default()),
        )
    });
    profile.sensors = profile.sensors.filter(|s| {
        !empty_value(
            &json!(s),
            json!(freergb_control::sensors::SensorGraph::default()),
        )
    });
    let empty = profile.channels.is_empty()
        && profile.assignments.is_none()
        && profile.curve_set.is_none()
        && profile.sensors.is_none();
    (!empty).then_some(profile)
}

/// Collects everything. `current_name` names the cooling setup in use now.
fn collect(
    engine: &SharedEngine,
    current_name: &str,
    app: Option<AppOptions>,
) -> Result<Backup, String> {
    let dirs = folders(engine)?;
    let mut backup = Backup {
        schema: SCHEMA.into(),
        version: VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        os: std::env::consts::OS.into(),
        app,
        ..Backup::default()
    };
    // Unreadable entries are left out instead of blocking the whole file.
    for name in profiles::list(&dirs.profiles).map_err(|e| e.to_string())? {
        if let Ok(state) = profiles::load(&dirs.profiles, &name) {
            backup.profiles.insert(name, state);
        }
    }
    for name in layouts::list(&dirs.layouts).map_err(|e| e.to_string())? {
        if let Ok(layout) = layouts::load(&dirs.layouts, &name) {
            backup.layouts.insert(name, layout);
        }
    }
    for name in custom_effects::list(&dirs.effects).map_err(|e| e.to_string())? {
        if let Ok(effect) = custom_effects::load(&dirs.effects, &name) {
            backup.effects.insert(name, effect);
        }
    }
    backup.curves = typed(request(engine, "cooling.curves.list", Value::Null)?)?;
    backup.macros = typed(request(engine, "macros.list", Value::Null)?)?;
    let automation = request(engine, "automation.get", Value::Null)?;
    backup.hotkeys = Some(typed(automation["hotkeys"]["bindings"].clone())?);
    backup.app_rules = Some(typed(automation["app_rules"]["rules"].clone())?);
    backup.network = Some(typed(
        request(engine, "network.get", Value::Null)?["devices"].clone(),
    )?);

    let mut engine = lock(engine);
    backup.state = Some(engine.current_state());
    backup.keyboard = Some(engine.keyboard.config.clone());
    backup.screen = Some(engine.screen_settings().clone());
    backup.headers = Some(engine.mainboard_rgb.settings().clone());
    backup.device_macros = Some(engine.device_macros.bindings.clone());
    let board = board(&engine);
    for name in engine.cooling_profiles.names() {
        if let Ok(document) = engine.cooling_profiles.export(&name, board.clone()) {
            backup.cooling.push(document);
        }
    }
    if let Some(profile) = current_cooling(&mut engine) {
        let mut name = current_name.to_owned();
        if !crate::cooling_profiles::valid_name(&name) {
            name = "Backup".into();
        }
        let mut current = crate::cooling_profiles::CoolingProfiles::default();
        let name = free_name(&name, |n| engine.cooling_profiles.get(n).is_some());
        if current.save(&name, profile).is_ok() {
            backup.cooling.push(current.export(&name, board)?);
        }
    }
    Ok(backup)
}

/// `name`, or `name 2`, `name 3`, ... until it is free.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base: String = name.chars().take(14).collect();
    let mut next = name.to_owned();
    let mut n = 1;
    while taken(&next) {
        n += 1;
        // Long names are shortened so the suffix still fits.
        next = if name.len() + 5 <= 64 {
            format!("{name} {n}")
        } else {
            format!("{} {n}", base.trim_end())
        };
    }
    next
}

impl Backup {
    /// Strict parsing and validation of every entry. Errors are stable codes.
    pub fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        let value: Value = serde_json::from_slice(bytes).map_err(|_| "backup:damaged")?;
        if value["schema"] != SCHEMA {
            return Err("backup:foreign");
        }
        match value["version"].as_u64() {
            Some(v) if v > u64::from(VERSION) => return Err("backup:newer"),
            Some(v) if v == u64::from(VERSION) => {}
            _ => return Err("backup:damaged"),
        }
        // Unknown fields come from a newer app even when the version was kept.
        let backup: Self = serde_json::from_value(value).map_err(|_| "backup:damaged")?;
        backup.validate().map_err(|_| "backup:damaged")?;
        Ok(backup)
    }

    fn validate(&self) -> Result<(), String> {
        let lengths = [
            self.profiles.len(),
            self.layouts.len(),
            self.effects.len(),
            self.cooling.len(),
            self.curves.len(),
            self.macros.len(),
        ];
        if lengths.iter().any(|&n| n > MAX_ENTRIES) {
            return Err("too many entries".into());
        }
        let names = self
            .profiles
            .keys()
            .chain(self.layouts.keys())
            .chain(self.effects.keys())
            .chain(self.curves.keys())
            .chain(self.macros.keys());
        for name in names {
            profiles::validate_name(name).map_err(|e| e.to_string())?;
        }
        self.state
            .iter()
            .chain(self.profiles.values())
            .try_for_each(State::validate)?;
        self.effects.values().try_for_each(EffectSpec::validate)?;
        if self
            .layouts
            .values()
            .any(|l| l.regions.values().any(|r| !r.is_valid()))
        {
            return Err("invalid device region".into());
        }
        for document in &self.cooling {
            if !crate::cooling_profiles::valid_name(&document.name) {
                return Err("invalid cooling profile name".into());
            }
            document.profile.validate()?;
        }
        self.curves.values().try_for_each(FanCurve::validate)?;
        self.macros
            .values()
            .try_for_each(MacroDefinition::validate)?;
        if let Some(screen) = &self.screen {
            screen.validate()?;
        }
        if let Some(keyboard) = &self.keyboard {
            keyboard.validate()?;
        }
        if let Some(headers) = &self.headers {
            headers.validate()?;
        }
        Ok(())
    }

    fn summary(&self) -> Value {
        json!({
            "created": self.created,
            "os": self.os,
            "app_version": self.app_version,
            "lighting": self.state.is_some(),
            "profiles": self.profiles.len(),
            "layouts": self.layouts.len(),
            "effects": self.effects.len(),
            "cooling": self.cooling.len(),
            "curves": self.curves.len(),
            "macros": self.macros.len(),
            "shortcuts": self.hotkeys.as_ref().map_or(0, Vec::len)
                + self.device_macros.as_ref().map_or(0, Vec::len)
                + self.app_rules.as_ref().map_or(0, Vec::len),
            "headers": self.headers.as_ref().map_or(0, |h| h.controllers.values().flatten().filter(|h| h.leds > 0).count()),
            "network": self.network.as_ref().map_or(0, Vec::len),
            "app": self.app.is_some(),
        })
    }
}

fn read(path: &Path) -> Result<Vec<u8>, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| "backup:unreadable")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("backup:unreadable");
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "backup:unreadable")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("backup:too_large");
    }
    Ok(bytes)
}

fn write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, path).map_err(|e| e.to_string())
}

fn digest(bytes: &[u8]) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn warn(warnings: &mut Vec<Value>, code: &str, name: &str) {
    warnings.push(json!({"code": code, "name": name}));
}

/// Settings that exist once: screen, keyboard, headers, lamps, key bindings,
/// shortcuts and rules, and the lighting in use. Only differences are written.
fn apply_single(engine: &SharedEngine, backup: &Backup, warnings: &mut Vec<Value>) {
    let skip = |warnings: &mut Vec<Value>, part: &str, result: Result<Value, String>| {
        if let Err(error) = result {
            tracing::warn!(%error, part, "settings part not loaded");
            warn(warnings, "part_failed", part);
        }
    };
    if let Some(screen) = &backup.screen {
        if lock(engine).screen_settings() != screen {
            skip(
                warnings,
                "screen",
                request(engine, "screen.set", json!(screen)),
            );
        }
    }
    if let Some(keyboard) = &backup.keyboard {
        if lock(engine).keyboard.config != *keyboard {
            let result = request(
                engine,
                "keyboard.reactive.configure",
                json!({"config": keyboard}),
            );
            skip(warnings, "keyboard", result);
        }
    }
    if let Some(headers) = &backup.headers {
        if lock(engine).mainboard_rgb.settings() != headers {
            let result = request(engine, "mainboard_rgb.save", json!({"settings": headers}));
            skip(warnings, "headers", result);
        }
    }
    if let Some(devices) = &backup.network {
        let result = request(engine, "network.set", json!({"devices": devices}));
        skip(warnings, "network", result);
    }
    if let Some(bindings) = &backup.device_macros {
        let result = lock(engine).device_macros.replace(bindings.clone());
        skip(warnings, "device_keys", result.map(|()| Value::Null));
    }
    if let Some(bindings) = &backup.hotkeys {
        let result = request(
            engine,
            "automation.hotkeys.save",
            json!({"bindings": bindings}),
        );
        skip(warnings, "shortcuts", result);
    }
    if let Some(rules) = &backup.app_rules {
        // Windows names end in .exe; a rule from the other system may not.
        let result = request(engine, "automation.app_rules.save", json!({"rules": rules}));
        skip(warnings, "rules", result);
    }
    if let Some(mut state) = backup.state.clone() {
        let mut engine = lock(engine);
        // Pausing is a momentary choice, not a setting to carry over.
        state.lighting_paused = engine.lighting_paused();
        if let Err(error) = engine.try_set_effect(state.effect.clone()) {
            tracing::warn!(%error, "effect from the file is not available");
            warn(warnings, "effect_missing", state.effect.name());
            state.effect = engine.effect().clone();
        }
        engine.apply_state(state);
    }
}

/// Switches off everything that could run imported macros or profiles by itself.
fn automation_off(engine: &SharedEngine) {
    for method in ["automation.app_rules.enable", "automation.hotkeys.enable"] {
        if let Err(error) = request(engine, method, json!({"enabled": false})) {
            tracing::warn!(%error, "could not switch automation off");
        }
    }
}

fn apply(engine: &SharedEngine, mut backup: Backup) -> Result<Vec<Value>, String> {
    let dirs = folders(engine)?;
    let previous = collect(engine, "", None)?;
    let mut point = RestorePoint::default();
    let mut warnings = Vec::new();

    // Plan first and record it, so that an interrupted load can be undone.
    for (name, state) in &backup.profiles {
        match previous.profiles.get(name) {
            Some(old) if old == state => {}
            Some(old) => {
                point.previous.profiles.insert(name.clone(), old.clone());
            }
            None => point.profiles.push(name.clone()),
        }
    }
    for (name, layout) in &backup.layouts {
        match previous.layouts.get(name) {
            Some(old) if old == layout => {}
            Some(old) => {
                point.previous.layouts.insert(name.clone(), old.clone());
            }
            None => point.layouts.push(name.clone()),
        }
    }
    for (name, effect) in &backup.effects {
        match previous.effects.get(name) {
            Some(old) if old == effect => {}
            Some(old) => {
                point.previous.effects.insert(name.clone(), old.clone());
            }
            None => point.effects.push(name.clone()),
        }
    }
    let mut macros_changed = false;
    let mut macro_count = previous.macros.len();
    backup.macros.retain(|name, definition| {
        match previous.macros.get(name) {
            Some(old) if json!(old) == json!(definition) => return false,
            Some(old) => {
                point.previous.macros.insert(name.clone(), old.clone());
            }
            None if macro_count >= 64 => {
                warn(&mut warnings, "full", name);
                return false;
            }
            None => {
                macro_count += 1;
                point.macros.push(name.clone());
            }
        }
        macros_changed = true;
        true
    });

    // Fan curves and cooling profiles never replace anything: what is in use
    // here must not change behind the user's back.
    let mut curves = previous.curves.clone();
    let mut new_curves = Vec::new();
    for (name, curve) in &backup.curves {
        if curves.values().any(|c| json!(c) == json!(curve)) && curves.contains_key(name) {
            continue;
        }
        let free = free_name(name, |n| curves.contains_key(n));
        if curves.len() >= 64 || profiles::validate_name(&free).is_err() {
            warn(&mut warnings, "full", name);
            continue;
        }
        curves.insert(free.clone(), curve.clone());
        new_curves.push((free.clone(), curve.clone()));
        point.curves.push(free);
    }

    let mut renamed = BTreeMap::new();
    let mut new_cooling = Vec::new();
    {
        let engine = lock(engine);
        let board = board(&engine);
        let devices: std::collections::BTreeSet<_> = engine
            .mainboard
            .channels()
            .iter()
            .filter_map(|c| crate::cooling_profiles::device_prefix(&c.sensor_id))
            .collect();
        let devices: Vec<_> = devices.into_iter().collect();
        let target = crate::cooling_profiles::Target {
            board,
            devices: &devices,
        };
        let mut count = engine.cooling_profiles.names().len();
        for document in &backup.cooling {
            let text = serde_json::to_string(document).map_err(|e| e.to_string())?;
            let imported = crate::cooling_profiles::import(&text, &BTreeMap::new(), &target);
            let Ok((name, profile, _)) = imported else {
                warn(&mut warnings, "cooling_skipped", &document.name);
                continue;
            };
            let same = engine
                .cooling_profiles
                .get(&name)
                .is_some_and(|p| json!(p) == json!(profile));
            if same {
                continue;
            }
            if count >= 32 {
                warn(&mut warnings, "full", &name);
                continue;
            }
            let free = free_name(&name, |n| {
                engine.cooling_profiles.get(n).is_some() || point.cooling.iter().any(|c| c == n)
            });
            count += 1;
            point.cooling.push(free.clone());
            renamed.insert(name, free.clone());
            new_cooling.push((free, profile));
        }
    }
    // Shortcuts and rules follow a profile that got a new name.
    for name in backup
        .hotkeys
        .iter_mut()
        .flatten()
        .filter_map(|b| b.cooling_profile.as_mut())
        .chain(
            backup
                .app_rules
                .iter_mut()
                .flatten()
                .filter_map(|r| r.cooling_profile.as_mut()),
        )
    {
        if let Some(new) = renamed.get(name) {
            *name = new.clone();
        }
    }

    fn keep<T: Serialize + Clone>(new: &mut Option<T>, old: &Option<T>, slot: &mut Option<T>) {
        if new.as_ref().is_some_and(|n| json!(n) != json!(old)) {
            *slot = old.clone();
        } else {
            *new = None;
        }
    }
    let p = &mut point.previous;
    keep(&mut backup.keyboard, &previous.keyboard, &mut p.keyboard);
    keep(&mut backup.screen, &previous.screen, &mut p.screen);
    keep(&mut backup.headers, &previous.headers, &mut p.headers);
    keep(&mut backup.network, &previous.network, &mut p.network);
    keep(
        &mut backup.device_macros,
        &previous.device_macros,
        &mut p.device_macros,
    );
    keep(&mut backup.hotkeys, &previous.hotkeys, &mut p.hotkeys);
    keep(&mut backup.app_rules, &previous.app_rules, &mut p.app_rules);
    if backup.state.is_some() {
        p.state = previous.state.clone();
    }
    point.previous.created = previous.created;
    write(&dirs.config.join(RESTORE_FILE), &point)?;

    if macros_changed || backup.hotkeys.is_some() || backup.app_rules.is_some() {
        automation_off(engine);
    }
    let io = |e: &dyn std::fmt::Display| e.to_string();
    for (name, state) in &backup.profiles {
        profiles::save(&dirs.profiles, name, state).map_err(|e| io(&e))?;
    }
    for (name, layout) in &backup.layouts {
        layouts::save(&dirs.layouts, name, layout).map_err(|e| io(&e))?;
    }
    for (name, effect) in &backup.effects {
        custom_effects::save(&dirs.effects, name, effect).map_err(|e| io(&e))?;
    }
    for (name, definition) in &backup.macros {
        request(
            engine,
            "macros.save",
            json!({"name": name, "definition": definition}),
        )?;
    }
    for (name, curve) in &new_curves {
        request(
            engine,
            "cooling.curves.save",
            json!({"name": name, "curve": curve}),
        )?;
    }
    for (name, profile) in new_cooling {
        lock(engine).cooling_profiles.save(&name, profile)?;
    }
    apply_single(engine, &backup, &mut warnings);
    Ok(warnings)
}

fn undo(engine: &SharedEngine) -> Result<Vec<Value>, String> {
    let dirs = folders(engine)?;
    let path = dirs.config.join(RESTORE_FILE);
    let bytes = read(&path)?;
    let point: RestorePoint = serde_json::from_slice(&bytes).map_err(|_| "backup:damaged")?;
    let old = &point.previous;
    let mut warnings = Vec::new();
    let io = |e: &dyn std::fmt::Display| e.to_string();

    if !point.macros.is_empty()
        || !old.macros.is_empty()
        || old.hotkeys.is_some()
        || old.app_rules.is_some()
    {
        automation_off(engine);
    }
    // Added entries may already be gone, or a load may have stopped early.
    for name in &point.profiles {
        let _ = profiles::delete(&dirs.profiles, name);
    }
    for name in &point.layouts {
        let _ = layouts::delete(&dirs.layouts, name);
    }
    for name in &point.effects {
        let _ = custom_effects::delete(&dirs.effects, name);
    }
    for name in &point.macros {
        let _ = request(engine, "macros.delete", json!({"name": name}));
    }
    for name in &point.curves {
        let _ = request(engine, "cooling.curves.delete", json!({"name": name}));
    }
    for name in &point.cooling {
        let _ = request(engine, "cooling.profiles.delete", json!({"name": name}));
    }
    for (name, state) in &old.profiles {
        profiles::save(&dirs.profiles, name, state).map_err(|e| io(&e))?;
    }
    for (name, layout) in &old.layouts {
        layouts::save(&dirs.layouts, name, layout).map_err(|e| io(&e))?;
    }
    for (name, effect) in &old.effects {
        custom_effects::save(&dirs.effects, name, effect).map_err(|e| io(&e))?;
    }
    for (name, definition) in &old.macros {
        request(
            engine,
            "macros.save",
            json!({"name": name, "definition": definition}),
        )?;
    }
    apply_single(engine, old, &mut warnings);
    std::fs::remove_file(path).map_err(|e| e.to_string())?;
    Ok(warnings)
}

fn file_param(params: &Value) -> Result<PathBuf, String> {
    params["path"]
        .as_str()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.extension().is_some_and(|e| e == "json"))
        .ok_or_else(|| "expected the absolute path of a .json file".into())
}

fn app_param(params: &Value) -> Result<Option<AppOptions>, String> {
    match &params["app"] {
        Value::Null => Ok(None),
        app => typed(app.clone()).map(Some),
    }
}

/// The `backup.*` API methods.
pub fn call(engine: &SharedEngine, method: &str, params: &Value) -> Result<Value, (i64, String)> {
    // One at a time: a load reads and writes many files.
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let failed = |e: String| (-32000, e);
    let restore_point = || folders(engine).map(|d| d.config.join(RESTORE_FILE));
    match method {
        "backup.status" => Ok(json!({
            "can_undo": restore_point().is_ok_and(|p| p.is_file()),
        })),
        "backup.export" => {
            let path = file_param(params).map_err(failed)?;
            let name = params["current_name"].as_str().unwrap_or("Backup");
            let app = app_param(params).map_err(failed)?;
            let backup = collect(engine, name, app).map_err(failed)?;
            let bytes = serde_json::to_vec_pretty(&backup).map_err(|e| failed(e.to_string()))?;
            // Never write a file that cannot be loaded again.
            if bytes.len() as u64 > MAX_BYTES {
                return Err(failed("backup:too_large".into()));
            }
            Backup::parse(&bytes).map_err(|e| failed(e.into()))?;
            write(&path, &backup).map_err(failed)?;
            Ok(json!({"summary": backup.summary()}))
        }
        "backup.inspect" | "backup.import" => {
            let path = file_param(params).map_err(failed)?;
            let bytes = read(&path).map_err(|e| failed(e.into()))?;
            let backup = Backup::parse(&bytes).map_err(|e| failed(e.into()))?;
            if method == "backup.inspect" {
                return Ok(json!({"summary": backup.summary(), "digest": digest(&bytes)}));
            }
            // Load exactly what was shown.
            if params["digest"] != digest(&bytes) {
                return Err(failed("backup:changed".into()));
            }
            let own = app_param(params).map_err(failed)?;
            let app = backup.app.clone();
            let summary = backup.summary();
            let result = apply(engine, backup);
            // The window's own options, so that undo can bring them back.
            if let (Ok(config), true) = (restore_point(), result.is_ok()) {
                if let Some(mut point) = read(&config)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<RestorePoint>(&b).ok())
                {
                    point.previous.app = own;
                    write(&config, &point).map_err(failed)?;
                }
            }
            match result {
                Ok(warnings) => Ok(json!({"summary": summary, "warnings": warnings, "app": app})),
                Err(error) => {
                    // Half a load is worse than none.
                    if let Err(undo_error) = undo(engine) {
                        tracing::warn!(%undo_error, "could not take back a failed load");
                    }
                    Err(failed(error))
                }
            }
        }
        "backup.undo" => {
            let app = restore_point()
                .ok()
                .and_then(|p| read(&p).ok())
                .and_then(|b| serde_json::from_slice::<RestorePoint>(&b).ok())
                .and_then(|p| p.previous.app);
            let warnings = undo(engine).map_err(failed)?;
            Ok(json!({"warnings": warnings, "app": app}))
        }
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
