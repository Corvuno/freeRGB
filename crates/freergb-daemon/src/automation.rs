//! Application rules and global shortcuts. They run in the service, so they
//! keep working when no GUI is open. Both are off until the user enables them;
//! that consent is remembered across restarts.
//!
//! Every action goes through the public API handlers, so the automation has the
//! same validation and safety policy as a manual click. No activity history is
//! kept.

use crate::{api, lock, SharedEngine};
use freergb_desktop::{Key, Registration};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) const RULES_FILE: &str = "application-profiles.json";
pub(crate) const HOTKEYS_FILE: &str = "hotkeys.json";
const CONSENT_FILE: &str = "automation.json";
const FILE_LIMIT: u64 = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub executable: String,
    /// Lighting profile; empty when the rule only switches cooling.
    pub profile: String,
    /// Cooling profile switched together with (or instead of) lighting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooling_profile: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub function_key: u8,
    pub alt: bool,
    pub shift: bool,
    /// Macro to run; empty when the shortcut switches a cooling profile.
    #[serde(default)]
    pub macro_name: String,
    /// Cooling profile to activate instead of a macro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooling_profile: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Consent {
    app_rules: bool,
    hotkeys: bool,
}

fn profile_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 64
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
}

fn cooling_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

/// Normalised (lower case) executable file name. Windows names end in `.exe`.
fn executable(text: &str, require_exe: bool) -> Option<String> {
    let text = text.trim().to_lowercase();
    let forbidden = |c: char| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    };
    if text.is_empty()
        || text.len() > 255
        || text.chars().any(forbidden)
        || (require_exe && (text.len() <= 4 || !text.ends_with(".exe")))
    {
        return None;
    }
    Some(text)
}

fn validate_rules(rules: &[Rule]) -> Result<(), String> {
    if rules.len() > 64 {
        return Err("At most 64 application rules".into());
    }
    let mut seen = BTreeSet::new();
    for rule in rules {
        let name = executable(&rule.executable, cfg!(windows))
            .ok_or("Use an executable filename, for example game.exe")?;
        let lighting_ok = if rule.profile.is_empty() {
            rule.cooling_profile.is_some()
        } else {
            profile_name_ok(&rule.profile)
        };
        let cooling_ok = rule.cooling_profile.as_deref().is_none_or(cooling_name_ok);
        if !seen.insert(name) || !lighting_ok || !cooling_ok {
            return Err("Duplicate application or invalid profile name".into());
        }
    }
    Ok(())
}

fn validate_bindings(bindings: &[Binding]) -> Result<(), String> {
    if bindings.len() > 16 {
        return Err("at most 16 hotkeys".into());
    }
    let mut seen = BTreeSet::new();
    for binding in bindings {
        if !(6..=10).contains(&binding.function_key) || !(binding.alt || binding.shift) {
            return Err(
                "use Ctrl plus Alt and/or Shift with F6–F10; F11 is reserved for cancel".into(),
            );
        }
        if let Some(name) = &binding.cooling_profile {
            if !binding.macro_name.is_empty() || !cooling_name_ok(name) {
                return Err("select either a saved macro or a cooling profile".into());
            }
        } else if !profile_name_ok(&binding.macro_name) {
            return Err("select a saved macro".into());
        }
        if !seen.insert((binding.function_key, binding.alt, binding.shift)) {
            return Err("duplicate hotkey".into());
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Automation {
    directory: Option<PathBuf>,
    rules: Vec<Rule>,
    bindings: Vec<Binding>,
    consent: Consent,
    /// Bumped on every change so the worker drops what it planned before.
    rules_revision: u64,
    hotkeys_revision: u64,
    /// Counts lighting profiles loaded by the service, for open GUIs.
    profile_revision: u64,
    foreground: Option<String>,
    rules_error: Option<String>,
    hotkeys_error: Option<String>,
    hotkeys_active: bool,
}

fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut text = String::new();
    file.take(FILE_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > FILE_LIMIT {
        return Err("Configuration file too large".into());
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

impl Automation {
    /// Whether an application rule or shortcut would activate this cooling profile.
    pub fn refers_to_cooling(&self, name: &str) -> bool {
        let name = Some(name);
        self.rules
            .iter()
            .any(|r| r.cooling_profile.as_deref() == name)
            || self
                .bindings
                .iter()
                .any(|b| b.cooling_profile.as_deref() == name)
    }
    /// Loads rules, shortcuts and consent from `directory` (the files earlier
    /// GUI versions wrote there keep working) and saves changes to it.
    pub fn with_directory(mut self, directory: PathBuf) -> Self {
        match read::<Vec<Rule>>(&directory.join(RULES_FILE))
            .and_then(|rules| validate_rules(&rules).map(|()| rules))
        {
            Ok(rules) => self.rules = rules,
            Err(error) => self.rules_error = Some(error),
        }
        match read::<Vec<Binding>>(&directory.join(HOTKEYS_FILE))
            .and_then(|bindings| validate_bindings(&bindings).map(|()| bindings))
        {
            Ok(bindings) => self.bindings = bindings,
            Err(error) => self.hotkeys_error = Some(error),
        }
        // Unreadable consent means no consent.
        self.consent = read(&directory.join(CONSENT_FILE)).unwrap_or_default();
        self.directory = Some(directory);
        self
    }

    fn write(&self, file: &str, value: &impl Serialize) -> Result<(), String> {
        let Some(directory) = &self.directory else {
            return Ok(()); // --no-state: in memory only
        };
        std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let path = directory.join(file);
        let temporary = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
        std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(temporary, path).map_err(|e| e.to_string())
    }

    fn view(&self, support: &Result<(), String>, shortcuts: &Result<(), String>) -> Value {
        json!({
            "app_rules": {
                "supported": support.is_ok(),
                "reason": support.as_ref().err(),
                "enabled": self.consent.app_rules,
                "active": support.is_ok() && self.consent.app_rules,
                "rules": self.rules,
                "foreground": self.foreground,
                "error": self.rules_error,
            },
            "hotkeys": {
                "supported": shortcuts.is_ok(),
                "reason": shortcuts.as_ref().err(),
                "enabled": self.consent.hotkeys,
                "active": self.hotkeys_active,
                "bindings": self.bindings,
                "error": self.hotkeys_error,
            },
            "profile_revision": self.profile_revision,
        })
    }
}

fn request(engine: &SharedEngine, method: &str, params: Value) -> Result<Value, String> {
    let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
    let reply: Value =
        serde_json::from_str(&api::handle_line(engine, &line).line).map_err(|e| e.to_string())?;
    match reply.get("error") {
        Some(error) => Err(error["message"].as_str().unwrap_or("request failed").into()),
        None => Ok(reply["result"].clone()),
    }
}

/// Everything referenced by rules or shortcuts must exist when enabling.
fn check_references<'a>(
    engine: &SharedEngine,
    profiles: impl Iterator<Item = &'a str>,
    cooling: impl Iterator<Item = &'a str>,
    macros: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let lighting = request(engine, "profiles.list", Value::Null).unwrap_or_default();
    for name in profiles {
        if !lighting
            .as_array()
            .is_some_and(|l| l.iter().any(|n| n == name))
        {
            return Err(format!("Profile {name:?} no longer exists"));
        }
    }
    let known_cooling = lock(engine).cooling_profiles.names();
    for name in cooling {
        if !known_cooling.iter().any(|n| n == name) {
            return Err(format!("cooling profile {name:?} no longer exists"));
        }
    }
    let known_macros = request(engine, "macros.list", Value::Null).unwrap_or_default();
    for name in macros {
        if known_macros.get(name).is_none() {
            return Err(format!("saved macro {name:?} no longer exists"));
        }
    }
    Ok(())
}

fn enable_rules(engine: &SharedEngine) -> Result<(), String> {
    freergb_desktop::support()?;
    let rules = lock(engine).automation.rules.clone();
    if rules.is_empty() {
        return Err("Add an application rule first".into());
    }
    validate_rules(&rules)?;
    check_references(
        engine,
        rules
            .iter()
            .map(|r| r.profile.as_str())
            .filter(|p| !p.is_empty()),
        rules.iter().filter_map(|r| r.cooling_profile.as_deref()),
        std::iter::empty(),
    )
}

fn enable_hotkeys(engine: &SharedEngine) -> Result<(), String> {
    freergb_desktop::shortcut_support()?;
    let bindings = lock(engine).automation.bindings.clone();
    validate_bindings(&bindings)?;
    check_references(
        engine,
        std::iter::empty(),
        bindings.iter().filter_map(|b| b.cooling_profile.as_deref()),
        bindings
            .iter()
            .filter(|b| b.cooling_profile.is_none())
            .map(|b| b.macro_name.as_str()),
    )
}

/// The `automation.*` API methods.
pub fn call(engine: &SharedEngine, method: &str, params: &Value) -> Result<Value, (i64, String)> {
    let invalid = |e: String| (-32602, e);
    let failed = |e: String| (-32000, e);
    let enabled = || {
        params["enabled"]
            .as_bool()
            .ok_or_else(|| (-32602, "expected {\"enabled\": bool}".to_string()))
    };
    match method {
        "automation.get" => {
            let support = freergb_desktop::support();
            let shortcuts = freergb_desktop::shortcut_support();
            Ok(lock(engine).automation.view(&support, &shortcuts))
        }
        "automation.programs" => Ok(freergb_desktop::programs()
            .into_iter()
            .filter(|p| executable(&p.executable, cfg!(windows)).is_some())
            .map(|p| json!({"name": p.name, "executable": p.executable, "running": p.running}))
            .collect()),
        "automation.app_rules.save" => {
            let rules: Vec<Rule> = serde_json::from_value(params["rules"].clone())
                .map_err(|e| invalid(e.to_string()))?;
            validate_rules(&rules).map_err(invalid)?;
            let mut engine = lock(engine);
            let automation = &mut engine.automation;
            automation.write(RULES_FILE, &rules).map_err(failed)?;
            automation.rules = rules;
            automation.rules_revision += 1;
            automation.rules_error = None;
            Ok(json!(true))
        }
        "automation.hotkeys.save" => {
            let bindings: Vec<Binding> = serde_json::from_value(params["bindings"].clone())
                .map_err(|e| invalid(e.to_string()))?;
            validate_bindings(&bindings).map_err(invalid)?;
            let mut engine = lock(engine);
            let automation = &mut engine.automation;
            automation.write(HOTKEYS_FILE, &bindings).map_err(failed)?;
            automation.bindings = bindings;
            automation.hotkeys_revision += 1;
            automation.hotkeys_error = None;
            Ok(json!(true))
        }
        "automation.app_rules.enable" | "automation.hotkeys.enable" => {
            let on = enabled()?;
            let rules = method == "automation.app_rules.enable";
            if on {
                if rules {
                    enable_rules(engine).map_err(failed)?;
                } else {
                    enable_hotkeys(engine).map_err(failed)?;
                }
            }
            let mut engine = lock(engine);
            let automation = &mut engine.automation;
            let mut consent = Consent {
                ..automation.consent
            };
            if rules {
                consent.app_rules = on;
            } else {
                consent.hotkeys = on;
            }
            // Turning off must work even when the file cannot be written.
            let written = automation.write(CONSENT_FILE, &consent);
            if on {
                written.map_err(failed)?;
            }
            automation.consent = consent;
            if rules {
                automation.rules_revision += 1;
                automation.rules_error = None;
                automation.foreground = None;
            } else {
                automation.hotkeys_revision += 1;
                automation.hotkeys_error = None;
                if !on {
                    automation.hotkeys_active = false;
                }
            }
            Ok(json!(true))
        }
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

/// Picks a rule once the same application stayed focused for two seconds.
#[derive(Default)]
struct Planner {
    candidate: Option<(String, Instant)>,
    handled: Option<String>,
}

impl Planner {
    fn observe(&mut self, app: Option<&str>, now: Instant, blocked: bool) -> Option<String> {
        let Some(app) = app else {
            self.candidate = None;
            return None;
        };
        if self.candidate.as_ref().is_none_or(|(c, _)| c != app) {
            self.candidate = Some((app.into(), now));
        }
        if blocked || self.handled.as_deref() == Some(app) {
            return None;
        }
        let (_, since) = self.candidate.as_ref()?;
        if now.duration_since(*since) >= Duration::from_secs(2) {
            self.handled = Some(app.into());
            return Some(app.into());
        }
        None
    }
}

#[derive(Default)]
struct Worker {
    planner: Planner,
    rules_revision: u64,
    last_poll: Option<Instant>,
    registration: Option<Registration>,
    /// Bindings matching the registered keys; the cancel key follows them.
    bound: Vec<Binding>,
    hotkeys_revision: Option<u64>,
    last_trigger: Option<(usize, Instant)>,
}

fn macro_running(engine: &SharedEngine) -> bool {
    request(engine, "macros.status", Value::Null).is_ok_and(|s| !s["running"].is_null())
}

impl Worker {
    fn app_rules(
        &mut self,
        engine: &SharedEngine,
        now: Instant,
        foreground: &dyn Fn() -> Option<String>,
    ) {
        let (enabled, revision) = {
            let e = lock(engine);
            (e.automation.consent.app_rules, e.automation.rules_revision)
        };
        if revision != self.rules_revision {
            self.planner = Planner::default();
            self.rules_revision = revision;
            self.last_poll = None;
        }
        if !enabled {
            freergb_desktop::rest(false);
            return;
        }
        if self
            .last_poll
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
        {
            return;
        }
        self.last_poll = Some(now);
        // The engine is not locked while asking the desktop.
        let current = || foreground().and_then(|name| executable(&name, false));
        let app = current();
        lock(engine).automation.foreground.clone_from(&app);
        let blocked = macro_running(engine);
        let Some(app) = self.planner.observe(app.as_deref(), now, blocked) else {
            return;
        };
        let rule = lock(engine)
            .automation
            .rules
            .iter()
            .find(|r| executable(&r.executable, false).as_deref() == Some(&app))
            .cloned();
        let Some(rule) = rule else {
            return;
        };
        // Focus or consent may have changed since the observation.
        if current().as_deref() != Some(app.as_str())
            || lock(engine).automation.rules_revision != revision
        {
            self.planner.handled = None;
            return;
        }
        let mut result = Ok(Value::Null);
        if !rule.profile.is_empty() {
            result = request(engine, "profiles.load", json!({"name": rule.profile}));
            if result.is_ok() {
                lock(engine).automation.profile_revision += 1;
            }
        }
        if let (true, Some(name)) = (result.is_ok(), &rule.cooling_profile) {
            // Same policy as a manual switch; a refused channel keeps firmware control.
            result = request(engine, "cooling.profiles.activate", json!({"name": name}));
        }
        lock(engine).automation.rules_error = result.err();
    }

    fn register(&mut self, engine: &SharedEngine) {
        let (enabled, revision, bindings) = {
            let e = lock(engine);
            let a = &e.automation;
            (a.consent.hotkeys, a.hotkeys_revision, a.bindings.clone())
        };
        if self.hotkeys_revision == Some(revision) {
            return;
        }
        self.hotkeys_revision = Some(revision);
        self.registration = None;
        self.bound.clear();
        let mut error = None;
        if enabled {
            let mut keys: Vec<Key> = bindings
                .iter()
                .map(|b| Key {
                    alt: b.alt,
                    shift: b.shift,
                    function: b.function_key,
                })
                .collect();
            // Ctrl+Shift+F11 cancels the running macro.
            keys.push(Key {
                alt: false,
                shift: true,
                function: 11,
            });
            match Registration::new(&keys) {
                Ok(registration) => {
                    self.registration = Some(registration);
                    self.bound = bindings;
                }
                Err(e) => error = Some(e),
            }
        }
        let mut e = lock(engine);
        e.automation.hotkeys_active = self.registration.is_some();
        if enabled {
            e.automation.hotkeys_error = error;
        }
    }

    fn trigger(&mut self, engine: &SharedEngine, index: usize, now: Instant) {
        if !lock(engine).automation.consent.hotkeys
            || self.last_trigger.is_some_and(|(last, at)| {
                last == index && now.duration_since(at) < Duration::from_millis(500)
            })
        {
            return;
        }
        self.last_trigger = Some((index, now));
        let result = match self.bound.get(index) {
            None => request(engine, "macros.cancel", Value::Null),
            Some(Binding {
                cooling_profile: Some(name),
                ..
            }) => request(engine, "cooling.profiles.activate", json!({"name": name})),
            Some(_) if macro_running(engine) => return,
            Some(binding) => request(engine, "macros.run", json!({"name": binding.macro_name})),
        };
        lock(engine).automation.hotkeys_error = result.err();
    }

    fn step(&mut self, engine: &SharedEngine) {
        let now = Instant::now();
        self.register(engine);
        let pressed = self
            .registration
            .as_mut()
            .map(Registration::pressed)
            .unwrap_or_default();
        for index in pressed {
            self.trigger(engine, index, now);
        }
        self.app_rules(engine, now, &freergb_desktop::foreground);
    }
}

/// Runs the automation until the process exits.
pub fn spawn(engine: SharedEngine) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("automation".into())
        .spawn(move || {
            let mut worker = Worker::default();
            loop {
                worker.step(&engine);
                std::thread::sleep(Duration::from_millis(50));
            }
        })
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use std::sync::{Arc, Mutex};

    fn rule(executable: &str, profile: &str, cooling: Option<&str>) -> Rule {
        Rule {
            executable: executable.into(),
            profile: profile.into(),
            cooling_profile: cooling.map(Into::into),
        }
    }

    #[test]
    fn paths_wildcards_and_duplicate_executables_are_rejected() {
        for name in ["C:\\game.exe", "../game.exe", "*.exe", "bad\n.exe", ""] {
            assert!(executable(name, false).is_none());
        }
        assert!(executable("game", true).is_none());
        assert_eq!(executable("blender", false).as_deref(), Some("blender"));
        assert_eq!(executable(" Game.EXE ", true).as_deref(), Some("game.exe"));
        assert!(validate_rules(&[
            rule("Game.exe", "Gaming", None),
            rule("GAME.EXE", "Other", None)
        ])
        .is_err());
        assert!(validate_rules(&[rule("game.exe", "", Some("Silent Night"))]).is_ok());
        assert!(validate_rules(&[rule("game.exe", "", None)]).is_err());
        assert!(validate_rules(&[rule("game.exe", "Gaming", Some(" bad"))]).is_err());
    }

    #[test]
    fn duplicate_and_reserved_shortcuts_are_rejected() {
        let binding = Binding {
            function_key: 8,
            alt: false,
            shift: true,
            macro_name: "Test".into(),
            cooling_profile: None,
        };
        assert!(validate_bindings(std::slice::from_ref(&binding)).is_ok());
        assert!(validate_bindings(&[binding.clone(), binding.clone()]).is_err());
        let reserved = Binding {
            function_key: 11,
            ..binding.clone()
        };
        assert!(validate_bindings(&[reserved]).is_err());
        let both = Binding {
            cooling_profile: Some("Silent".into()),
            ..binding
        };
        assert!(validate_bindings(&[both]).is_err());
    }

    #[test]
    fn focus_must_stabilize_and_a_running_macro_defers() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut p = Planner::default();
        assert_eq!(p.observe(Some("a"), at(0), false), None);
        assert_eq!(p.observe(Some("b"), at(1), false), None);
        assert_eq!(p.observe(Some("a"), at(2), false), None);
        assert_eq!(p.observe(Some("a"), at(4), false), Some("a".into()));
        assert_eq!(p.observe(Some("a"), at(100), false), None);
        p.observe(None, at(101), false);
        p.observe(Some("c"), at(102), true);
        assert_eq!(p.observe(Some("c"), at(110), true), None);
        assert_eq!(p.observe(Some("c"), at(111), false), Some("c".into()));
    }

    fn engine(directory: &Path) -> SharedEngine {
        let mut engine = Engine::new(crate::state::State::default().effect, 30)
            .with_profiles_dir(directory.join("profiles"));
        engine.automation = std::mem::take(&mut engine.automation).with_directory(directory.into());
        Arc::new(Mutex::new(engine))
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("freergb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn rules_and_consent_survive_a_restart_and_drive_profiles() {
        let directory = scratch("automation-rules");
        // A rule file written by an earlier GUI, without the cooling field.
        std::fs::write(
            directory.join(RULES_FILE),
            r#"[{"executable":"Game.exe","profile":"Gaming"}]"#,
        )
        .unwrap();
        let first = engine(&directory);
        assert!(!lock(&first).automation.consent.app_rules, "off by default");
        request(&first, "profiles.save", json!({"name":"Gaming"})).unwrap();
        // Enabling needs a desktop session, so grant consent through the file.
        lock(&first)
            .automation
            .write(
                CONSENT_FILE,
                &Consent {
                    app_rules: true,
                    hotkeys: false,
                },
            )
            .unwrap();
        let restarted = engine(&directory);
        let mut worker = Worker::default();
        let start = Instant::now();
        let game = || Some("GAME.exe".to_string());
        for second in 0..4 {
            worker.app_rules(&restarted, start + Duration::from_secs(second), &game);
        }
        {
            let e = lock(&restarted);
            assert_eq!(e.automation.profile_revision, 1);
            assert_eq!(e.automation.rules_error, None);
            assert_eq!(e.automation.foreground.as_deref(), Some("game.exe"));
        }
        request(
            &restarted,
            "automation.app_rules.enable",
            json!({"enabled":false}),
        )
        .unwrap();
        assert!(!lock(&engine(&directory)).automation.consent.app_rules);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn api_validates_saves_and_refuses_missing_references() {
        let directory = scratch("automation-api");
        let engine = engine(&directory);
        let get = || request(&engine, "automation.get", Value::Null).unwrap();
        assert_eq!(get()["app_rules"]["rules"], json!([]));
        assert!(request(
            &engine,
            "automation.app_rules.save",
            json!({"rules":[{"executable":"../x","profile":"P"}]})
        )
        .is_err());
        request(
            &engine,
            "automation.app_rules.save",
            json!({"rules":[{"executable":"x.exe","profile":"Missing"}]}),
        )
        .unwrap();
        assert_eq!(get()["app_rules"]["rules"][0]["executable"], "x.exe");
        assert!(request(
            &engine,
            "automation.app_rules.enable",
            json!({"enabled":true})
        )
        .is_err());
        assert_eq!(get()["app_rules"]["enabled"], false);
        request(
            &engine,
            "automation.hotkeys.save",
            json!({"bindings":[{"function_key":8,"alt":true,"shift":false,"macro_name":"Missing"}]}),
        )
        .unwrap();
        assert!(request(
            &engine,
            "automation.hotkeys.enable",
            json!({"enabled":true})
        )
        .is_err());
        assert_eq!(get()["hotkeys"]["active"], false);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
