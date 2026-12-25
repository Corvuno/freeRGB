use super::*;
use crate::engine::Engine;
use freergb_core::Rgb;
use std::sync::{Arc, Mutex};

struct Computer {
    engine: SharedEngine,
    dir: PathBuf,
}

impl Computer {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("freergb-backup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30)
            .with_state_file(dir.join("state.json"));
        Self {
            engine: Arc::new(Mutex::new(engine)),
            dir,
        }
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        request(&self.engine, method, params).unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    fn error(&self, method: &str, params: Value) -> String {
        request(&self.engine, method, params).expect_err(method)
    }

    fn file(&self) -> PathBuf {
        self.dir.join("export.freergb.json")
    }

    fn export(&self) -> PathBuf {
        let path = self.file();
        self.ok(
            "backup.export",
            json!({"path": path, "current_name": "Old PC",
                   "app": {"language": "de", "theme": 2, "automatic_updates": false}}),
        );
        path
    }

    fn load(&self, path: &Path) -> Value {
        let shown = self.ok("backup.inspect", json!({"path": path}));
        self.ok(
            "backup.import",
            json!({"path": path, "digest": shown["digest"],
                   "app": {"language": null, "theme": 0, "automatic_updates": true}}),
        )
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn curve(duty: f32) -> Value {
    let mut curve = FanCurve {
        minimum_percent: duty,
        ..FanCurve::default()
    };
    for point in &mut curve.points {
        point.duty_percent = point.duty_percent.max(duty);
    }
    json!(curve)
}

fn cooling_profile() -> Value {
    json!({"channels": [{
        "control_id": "/lpc/it8689e/0/control/0",
        "temperature_id": "/lpc/it8689e/0/temperature/0",
        "rpm_id": "/lpc/it8689e/0/fan/0",
        "curve": curve(40.0),
        "confirmed_fan": true,
    }]})
}

fn macro_typing(text: &str) -> Value {
    json!({"repeat": 1, "steps": [{"type": "text", "text": text}]})
}

#[test]
fn settings_move_to_another_computer_and_back() {
    let old = Computer::new("old");
    old.ok(
        "effects.set",
        json!({"type": "solid", "color": {"r": 0, "g": 0, "b": 255}}),
    );
    old.ok("brightness.set", json!({"value": 0.5}));
    old.ok("profiles.save", json!({"name": "Night"}));
    old.ok("layouts.save", json!({"name": "Desk"}));
    old.ok(
        "cooling.curves.save",
        json!({"name": "Quiet", "curve": curve(40.0)}),
    );
    old.ok(
        "cooling.profiles.save",
        json!({"name": "Game", "profile": cooling_profile()}),
    );
    old.ok(
        "macros.save",
        json!({"name": "Hello", "definition": macro_typing("hi")}),
    );
    old.ok(
        "automation.hotkeys.save",
        json!({"bindings": [{"function_key": 6, "alt": true, "shift": false,
               "macro_name": "", "cooling_profile": "Game"}]}),
    );
    let path = old.export();

    let new = Computer::new("new");
    // Same names with other content: fan settings stay, lighting is replaced.
    new.ok(
        "cooling.profiles.save",
        json!({"name": "Game", "profile": {}}),
    );
    new.ok(
        "cooling.curves.save",
        json!({"name": "Quiet", "curve": curve(60.0)}),
    );
    new.ok("profiles.save", json!({"name": "Night"}));
    new.ok(
        "macros.save",
        json!({"name": "Hello", "definition": macro_typing("mine")}),
    );
    let before = lock(&new.engine).current_state();

    let shown = new.ok("backup.inspect", json!({"path": path}));
    assert_eq!(shown["summary"]["profiles"], 1);
    assert_eq!(shown["summary"]["cooling"], 1);
    assert_eq!(
        lock(&new.engine).current_state(),
        before,
        "looking changes nothing"
    );
    assert_eq!(new.ok("backup.status", Value::Null)["can_undo"], false);

    let loaded = new.load(&path);
    assert_eq!(loaded["app"]["theme"], 2);
    assert_eq!(loaded["warnings"], json!([]));
    assert_eq!(lock(&new.engine).current_state().brightness, 0.5);
    assert_eq!(new.ok("layouts.list", Value::Null), json!(["Desk"]));
    assert_eq!(
        new.ok("macros.list", Value::Null)["Hello"]["steps"][0]["text"],
        "hi"
    );

    // Fan settings were added beside the own ones and not switched on.
    let cooling = new.ok("cooling.profiles.list", Value::Null);
    assert_eq!(cooling["active"], Value::Null);
    let imported = new.ok("cooling.profiles.get", json!({"name": "Game 2"}));
    assert_eq!(imported["channels"][0]["confirmed_fan"], false);
    assert_eq!(
        new.ok("cooling.profiles.get", json!({"name": "Game"}))["channels"],
        json!([])
    );
    let curves = new.ok("cooling.curves.list", Value::Null);
    assert_eq!(curves["Quiet"]["minimum_percent"], 60.0);
    assert_eq!(curves["Quiet 2"]["minimum_percent"], 40.0);
    let automation = new.ok("automation.get", Value::Null);
    assert_eq!(automation["hotkeys"]["enabled"], false);
    assert_eq!(
        automation["hotkeys"]["bindings"][0]["cooling_profile"],
        "Game 2"
    );

    let undone = new.ok("backup.undo", Value::Null);
    assert_eq!(undone["app"]["automatic_updates"], true);
    assert_eq!(undone["warnings"], json!([]));
    assert_eq!(lock(&new.engine).current_state(), before);
    assert_eq!(new.ok("layouts.list", Value::Null), json!([]));
    assert_eq!(new.ok("profiles.list", Value::Null), json!(["Night"]));
    assert_eq!(
        new.ok("macros.list", Value::Null)["Hello"]["steps"][0]["text"],
        "mine"
    );
    assert_eq!(
        new.ok("cooling.profiles.list", Value::Null)["profiles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(new.ok("cooling.curves.list", Value::Null)["Quiet 2"].is_null());
    assert_eq!(
        new.ok("automation.get", Value::Null)["hotkeys"]["bindings"],
        json!([])
    );
    assert_eq!(new.ok("backup.status", Value::Null)["can_undo"], false);
}

#[test]
fn loading_twice_adds_nothing_twice() {
    let old = Computer::new("twice-old");
    old.ok(
        "cooling.profiles.save",
        json!({"name": "Game", "profile": cooling_profile()}),
    );
    old.ok(
        "cooling.curves.save",
        json!({"name": "Quiet", "curve": curve(40.0)}),
    );
    let path = old.export();
    let new = Computer::new("twice-new");
    new.load(&path);
    new.load(&path);
    assert_eq!(
        new.ok("cooling.profiles.list", Value::Null)["profiles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        new.ok("cooling.curves.list", Value::Null)
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn bad_files_change_nothing() {
    let pc = Computer::new("bad");
    pc.ok("profiles.save", json!({"name": "Night"}));
    let good = std::fs::read_to_string(pc.export()).unwrap();
    let before = lock(&pc.engine).current_state();
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut value: Value = serde_json::from_str(&good).unwrap();
        f(&mut value);
        value.to_string()
    };
    let cases = [
        (good[..good.len() / 2].to_owned(), "backup:damaged"),
        ("{\"a\":1}".into(), "backup:foreign"),
        (edit(&|v| v["version"] = json!(2)), "backup:newer"),
        (edit(&|v| v["surprise"] = json!(1)), "backup:damaged"),
        (
            edit(&|v| v["state"]["brightness"] = json!(7)),
            "backup:damaged",
        ),
        (
            edit(&|v| v["profiles"]["../escape"] = v["profiles"]["Night"].clone()),
            "backup:damaged",
        ),
        (" ".repeat(MAX_BYTES as usize + 1), "backup:too_large"),
    ];
    let path = pc.dir.join("bad.json");
    for (text, code) in cases {
        std::fs::write(&path, text).unwrap();
        assert_eq!(pc.error("backup.inspect", json!({"path": path})), code);
        assert_eq!(
            pc.error("backup.import", json!({"path": path, "digest": "x"})),
            code
        );
    }
    std::fs::write(&path, &good).unwrap();
    assert_eq!(
        pc.error("backup.import", json!({"path": path, "digest": "x"})),
        "backup:changed"
    );
    pc.error("backup.inspect", json!({"path": "relative.json"}));
    pc.error("backup.export", json!({"path": pc.dir.join("state.txt")}));
    assert_eq!(lock(&pc.engine).current_state(), before);
    assert!(!pc.dir.join(RESTORE_FILE).exists());
}

#[test]
fn the_file_holds_no_secrets_or_consent() {
    let pc = Computer::new("secrets");
    let text = std::fs::read_to_string(pc.export()).unwrap();
    for word in [
        "consent",
        "enabled_at",
        "\"cid\"",
        "file_sensors",
        "unlock",
        "onboarding",
        "token",
    ] {
        assert!(!text.contains(word), "{word}");
    }
}

#[test]
fn an_effect_that_is_not_installed_keeps_the_current_one() {
    let pc = Computer::new("effect");
    let path = pc.export();
    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    file["state"]["effect"] =
        json!({"type": "marketplace", "id": "aurora", "version": "1.0.0", "parameters": {}});
    std::fs::write(&path, file.to_string()).unwrap();
    let before = lock(&pc.engine).current_state().effect;
    let loaded = pc.load(&path);
    assert_eq!(loaded["warnings"][0]["code"], "effect_missing");
    assert_eq!(lock(&pc.engine).current_state().effect, before);
}
