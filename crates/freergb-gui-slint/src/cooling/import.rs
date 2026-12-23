//! Import of a FanControl configuration as a cooling profile. The service
//! converts and checks the file; this side finds it, lets the user confirm
//! each fan on its own and never starts anything by itself.

use super::fans::{board_temperatures, channels};
use super::{ask, connected, locked, Ask, Shared};
use crate::ctx::{error_text, on_ui, Ctx};
use crate::i18n::{t, tf};
use crate::models::{index_of, keep_list, set_model, strings};
use crate::ui::{FanImport, ImportFan, ImportTemperature};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

/// One fan of the file and what the user decided about it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fan {
    fan: String,
    name: String,
    /// Why it cannot be imported.
    problem: String,
    notes: String,
    /// Temperature sources that do not exist here under the same id.
    missing: Vec<String>,
    /// The file does not match this computer, so the user picks the channels.
    choose: bool,
    control: String,
    rpm: String,
    confirmed: bool,
}

#[derive(Default)]
struct Import {
    document: Value,
    fans: Vec<Fan>,
    /// Source in the file -> temperature here, chosen by the user.
    temperatures: BTreeMap<String, String>,
    name: String,
    /// The import is on its way to the service.
    busy: bool,
}

type State = Rc<RefCell<Import>>;

fn lines(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

/// The fans of a preview, none of them confirmed. Suggested channels count
/// only if they exist in `controls` and `rpms`.
fn fans(preview: &Value, controls: &[(String, String)], rpms: &[(String, String)]) -> Vec<Fan> {
    let known = |value: &Value, list: &[(String, String)]| {
        let id = value.as_str().unwrap_or_default();
        list.iter()
            .find(|c| c.0 == id)
            .map(|c| c.0.clone())
            .unwrap_or_default()
    };
    let all = preview["fans"].as_array().into_iter().flatten();
    all.map(|f| {
        let control = known(&f["suggested_control_id"], controls);
        let rpm = known(&f["suggested_rpm_id"], rpms);
        let word = |key: &str| f[key].as_str().unwrap_or_default().to_owned();
        let sources = f["temperatures"].as_object().into_iter().flatten();
        let missing = sources
            .filter(|(_, here)| here.is_null())
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        // A source that is only absent here can be replaced by the user.
        let problem = match word("problem") {
            p if missing.iter().any(|id| p.contains(id.as_str())) => String::new(),
            p => p,
        };
        Fan {
            fan: word("fan"),
            name: word("name"),
            problem,
            notes: lines(&f["notes"]).join("\n"),
            missing,
            choose: control.is_empty() || rpm.is_empty(),
            control,
            rpm,
            confirmed: false,
        }
    })
    .collect()
}

impl Import {
    /// Whether the user chose everything that this fan needs.
    fn complete(&self, f: &Fan) -> bool {
        !f.control.is_empty()
            && !f.rpm.is_empty()
            && f.missing.iter().all(|m| self.temperatures.contains_key(m))
    }

    /// Parameters of the import; `None` while something is missing.
    fn request(&self) -> Option<Value> {
        let chosen: Vec<&Fan> = self
            .fans
            .iter()
            .filter(|f| f.confirmed && f.problem.is_empty())
            .collect();
        let name = self.name.trim();
        if self.busy
            || name.is_empty()
            || chosen.is_empty()
            || !chosen.iter().all(|f| self.complete(f))
        {
            return None;
        }
        let fans: Vec<Value> = chosen
            .iter()
            .map(|f| {
                json!({ "fan": f.fan, "control_id": f.control, "rpm_id": f.rpm,
                    "confirmed_fan": true })
            })
            .collect();
        Some(
            json!({ "document": self.document, "name": name, "fans": fans,
            "temperatures": self.temperatures }),
        )
    }
}

/// `FanControl`, or with a number if a profile already has that name.
fn free_name(profiles: &Value) -> String {
    let all = profiles["profiles"].as_array().into_iter().flatten();
    let used: BTreeSet<&str> = all.filter_map(|p| p["name"].as_str()).collect();
    std::iter::once("FanControl".to_owned())
        .chain((2..).map(|i| format!("FanControl {i}")))
        .find(|n| !used.contains(n.as_str()))
        .expect("a free name")
}

fn names(list: &[(String, String)]) -> Vec<String> {
    list.iter().map(|c| c.1.clone()).collect()
}

fn position(list: &[(String, String)], id: &str) -> i32 {
    let ids: Vec<String> = list.iter().map(|c| c.0.clone()).collect();
    index_of(&ids, id)
}

/// Choices for the temperatures that this fan's curve misses here.
fn temperatures(
    s: &Import,
    fan: &Fan,
    here: &[(String, String)],
    old: Option<ModelRc<ImportTemperature>>,
) -> ModelRc<ImportTemperature> {
    let old = old.unwrap_or_default();
    let rows = fan.missing.iter().enumerate().map(|(i, id)| {
        let picked = s.temperatures.get(id);
        ImportTemperature {
            source: id.as_str().into(),
            options: keep_list(old.row_data(i).map(|o| o.options), names(here)),
            picked: picked.map_or(-1, |t| position(here, t)),
        }
    });
    let mut next = old.clone();
    set_model(&old, rows.collect(), |m| next = m);
    next
}

fn show(ctx: &Ctx, s: &Import) {
    let ui = ctx.ui();
    let g = ui.global::<FanImport>();
    let list = ctx.slice("cooling_channels");
    let (controls, rpms) = (channels(&list, "control"), channels(&list, "fan"));
    let here = board_temperatures(&ctx.slice("monitoring_sensors"));
    let speeds = |id: &str| {
        let all = list.as_array().into_iter().flatten();
        let mut found = all.filter(|c| c["kind"] == "fan" && c["reading"]["id"] == id);
        let value = found.next().and_then(|c| c["reading"]["value"].as_f64());
        value.map_or(String::new(), |v| format!(" · {v:.0} RPM"))
    };
    let old = g.get_fans();
    let label = |list: &[(String, String)], id: &str| {
        let found = list.iter().find(|c| c.0 == id);
        found.map_or(String::new(), |c| c.1.clone())
    };
    let rows = s.fans.iter().enumerate().map(|(i, f)| {
        let old = old.row_data(i);
        ImportFan {
            name: f.name.as_str().into(),
            channel: if f.choose {
                "".into()
            } else {
                let rpm = t("cooling.liveSession.matchingFanRpm");
                let (control, fan) = (label(&controls, &f.control), label(&rpms, &f.rpm));
                format!("{control}\n{rpm}: {fan}{}", speeds(&f.rpm)).into()
            },
            problem: f.problem.as_str().into(),
            notes: f.notes.as_str().into(),
            choose: f.choose,
            control: position(&controls, &f.control),
            controls: keep_list(old.as_ref().map(|o| o.controls.clone()), names(&controls)),
            rpm: position(&rpms, &f.rpm),
            rpms: keep_list(old.as_ref().map(|o| o.rpms.clone()), names(&rpms)),
            temperatures: temperatures(s, f, &here, old.map(|o| o.temperatures)),
            ready: s.complete(f),
            confirmed: f.confirmed,
        }
    });
    set_model(&old, rows.collect(), |m| g.set_fans(m));
    g.set_name(s.name.as_str().into());
    g.set_can_import(connected(ctx) && s.request().is_some());
}

/// Path chosen in the system's file dialog; `None` if it was closed.
fn choose_file(title: &str) -> Result<Option<PathBuf>, ()> {
    let picked = |command: &mut Command| {
        let output = command.output().ok()?;
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Some((output.status.success() && !path.is_empty()).then(|| PathBuf::from(path)))
    };
    if cfg!(windows) {
        let mut command = Command::new("powershell");
        command
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command"])
            .arg(
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
                 Add-Type -AssemblyName System.Windows.Forms; \
                 $d = New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Title = $env:FREERGB_TEXT; $d.Filter = 'FanControl (*.json)|*.json'; \
                 $p = Join-Path ${env:ProgramFiles(x86)} 'FanControl\\Configurations'; \
                 if (Test-Path $p) { $d.InitialDirectory = $p }; \
                 $w = New-Object System.Windows.Forms.Form -Property @{TopMost = $true}; \
                 if ($d.ShowDialog($w) -eq 'OK') { [Console]::Out.Write($d.FileName) }",
            )
            .env("FREERGB_TEXT", title);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        return picked(&mut command).ok_or(());
    }
    picked(
        Command::new("zenity")
            .args(["--file-selection", "--file-filter=*.json"])
            .arg(format!("--title={title}")),
    )
    .or_else(|| {
        let mut command = Command::new("kdialog");
        picked(command.args(["--title", title, "--getopenfilename", ".", "*.json"]))
    })
    .ok_or(())
}

/// The file as JSON, or a message for the user.
fn read(path: &std::path::Path) -> Result<Value, String> {
    // The local API takes requests up to 256 KiB.
    const LIMIT: u64 = 240 * 1024;
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > LIMIT {
        return Err(t("cooling.fancontrol.unreadable"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| t("cooling.fancontrol.unreadable"))
}

/// Asks the service what it can take from the file and opens the dialog.
fn open(ctx: &Ctx, state: &State, document: Value) {
    let state = state.clone();
    let params = json!({ "document": document });
    ctx.call(
        "cooling.fancontrol.preview",
        params,
        move |ctx, reply| match reply {
            Ok(preview) => {
                let list = ctx.slice("cooling_channels");
                let mut s = state.borrow_mut();
                *s = Import {
                    document,
                    fans: fans(
                        &preview,
                        &channels(&list, "control"),
                        &channels(&list, "fan"),
                    ),
                    name: free_name(&ctx.slice("cooling_profiles")),
                    ..Import::default()
                };
                let ui = ctx.ui();
                let g = ui.global::<FanImport>();
                g.set_left_out(strings(lines(&preview["unknown"])));
                g.set_error("".into());
                g.set_done("".into());
                show(ctx, &s);
                g.set_open(true);
            }
            Err(error) => ctx.fail(&error),
        },
    );
}

/// What the finished import left out or changed.
fn report(reply: &Value) -> Vec<String> {
    let entry = |v: &Value, key: &str| {
        let word = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        format!("{}: {}", word(key), word("reason"))
    };
    let each = |list: &str, key: &'static str| {
        let all = reply[list].as_array().cloned().unwrap_or_default();
        all.into_iter()
            // The user left these out on purpose.
            .filter(|v| v["reason"] != "Not confirmed")
            .map(move |v| entry(&v, key))
    };
    each("skipped", "name")
        .chain(each("not_ready", "control_id"))
        .chain(lines(&reply["notes"]))
        .collect()
}

fn import(ctx: &Ctx, state: &State) {
    let Some(params) = state.borrow().request() else {
        return;
    };
    state.borrow_mut().busy = true;
    show(ctx, &state.borrow());
    let state = state.clone();
    ctx.call("cooling.fancontrol.import", params, move |ctx, reply| {
        state.borrow_mut().busy = false;
        let ui = ctx.ui();
        let g = ui.global::<FanImport>();
        g.set_error("".into());
        match reply {
            Ok(reply) => {
                g.set_report(strings(report(&reply)));
                let none = |v: &Value| v.as_array().is_none_or(Vec::is_empty);
                g.set_can_activate(none(&reply["not_ready"]) && !locked(ctx));
                match reply["name"].as_str() {
                    Some(name) => {
                        state.borrow_mut().name = name.to_owned();
                        g.set_done(tf("cooling.fancontrol.done", &[("name", name)]).into());
                    }
                    None => {
                        let reasons = report(&reply).join("\n");
                        let text = format!("{}\n{reasons}", t("cooling.fancontrol.none"));
                        g.set_error(text.trim().into());
                    }
                }
            }
            Err(error) => g.set_error(error_text(&error).into()),
        }
        show(ctx, &state.borrow());
    });
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let state = State::default();
    let ui = ctx.ui();
    let g = ui.global::<FanImport>();
    thread_local! {
        // Only the UI thread may touch the state; the file dialog has its own.
        static OPENED: RefCell<Option<State>> = const { RefCell::new(None) };
    }
    OPENED.set(Some(state.clone()));

    let c = ctx.clone();
    g.on_choose_file(move || {
        c.ui().global::<FanImport>().set_choosing(true);
        let title = t("cooling.fancontrol.pick");
        std::thread::spawn(move || {
            let chosen = choose_file(&title);
            let file = chosen.map(|path| path.map(|p| read(&p)));
            on_ui(move |ctx| {
                ctx.ui().global::<FanImport>().set_choosing(false);
                match (file, OPENED.with_borrow(Clone::clone)) {
                    (Ok(Some(Ok(document))), Some(state)) => open(ctx, &state, document),
                    (Ok(Some(Err(error))), _) => ctx.toast_error(&error),
                    (Err(()), _) => ctx.toast_error(&t("cooling.fancontrol.noDialog")),
                    _ => {}
                }
            });
        });
    });
    let c = ctx.clone();
    g.on_close(move || c.ui().global::<FanImport>().set_open(false));

    macro_rules! change {
        (|$s:ident, $ctx:ident $(, $arg:ident: $ty:ty)*| $body:expr) => {{
            let (c, state) = (ctx.clone(), state.clone());
            move |$($arg: $ty),*| {
                let ($ctx, mut guard) = (&c, state.borrow_mut());
                let $s = &mut *guard;
                $body;
                show($ctx, $s);
            }
        }};
    }
    g.on_confirm(change!(|s, _ctx, i: i32, on: bool| {
        if let Some(fan) = s.fans.get_mut(i as usize) {
            fan.confirmed = on;
        }
    }));
    g.on_pick_channel(change!(|s,
                               ctx,
                               i: i32,
                               kind: SharedString,
                               picked: i32| {
        let all = channels(&ctx.slice("cooling_channels"), &kind);
        let id = all.get(picked.max(0) as usize).map(|c| c.0.clone());
        if let (Some(fan), Some(id)) = (s.fans.get_mut(i as usize), id) {
            // The confirmation belongs to exactly these channels.
            fan.confirmed = false;
            if kind.as_str() == "control" {
                fan.control = id;
            } else {
                fan.rpm = id;
            }
        }
    }));
    g.on_pick_temperature(change!(|s, ctx, source: SharedString, picked: i32| {
        let here = board_temperatures(&ctx.slice("monitoring_sensors"));
        if let Some(t) = here.get(picked.max(0) as usize) {
            // Confirmations made with another temperature do not carry over.
            for fan in &mut s.fans {
                fan.confirmed &= !fan.missing.iter().any(|m| *m == source.as_str());
            }
            s.temperatures.insert(source.into(), t.0.clone());
        }
    }));
    g.on_set_name(change!(|s, _ctx, name: SharedString| s.name = name.into()));
    let (c, s) = (ctx.clone(), state.clone());
    g.on_import(move || import(&c, &s));
    let (c, shared) = (ctx.clone(), shared.clone());
    g.on_activate(move || {
        c.ui().global::<FanImport>().set_open(false);
        let name = state.borrow().name.clone();
        ask(
            &c,
            &mut shared.borrow_mut(),
            Ask::Activate(name.clone()),
            name,
            t("cooling.live.confirmStart"),
            t("cooling.liveSession.continue"),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(ids: &[&str]) -> Vec<(String, String)> {
        ids.iter()
            .map(|i| ((*i).into(), format!("name of {i}")))
            .collect()
    }

    fn preview() -> Value {
        json!({"unknown": [], "fans": [
            {"fan": "c0", "name": "Front", "problem": null, "notes": ["raised"],
             "suggested_control_id": "c0", "suggested_rpm_id": "f0", "temperatures": {"cpu": "cpu"}},
            {"fan": "c1", "name": "Rear", "problem": "Temperature sensor old is not present here",
             "notes": [], "suggested_control_id": null, "suggested_rpm_id": null,
             "temperatures": {"old": null}},
            {"fan": "c2", "name": "Pump", "problem": "Looks like a pump; pumps are not imported",
             "notes": [], "suggested_control_id": "c0", "suggested_rpm_id": "f0", "temperatures": {}}]})
    }

    fn import() -> Import {
        Import {
            fans: fans(&preview(), &list(&["c0", "c9"]), &list(&["f0", "f9"])),
            name: "FanControl".into(),
            ..Import::default()
        }
    }

    #[test]
    fn nothing_is_confirmed_until_the_user_does_it() {
        let mut s = import();
        assert!(s.fans.iter().all(|f| !f.confirmed));
        assert!(s.request().is_none());
        s.fans[0].confirmed = true;
        let request = s.request().unwrap();
        assert_eq!(request["fans"].as_array().unwrap().len(), 1);
        assert_eq!(request["fans"][0]["control_id"], "c0");
        s.busy = true;
        assert!(s.request().is_none(), "not twice");
    }

    #[test]
    fn a_pump_is_never_sent_even_if_it_were_marked() {
        let mut s = import();
        s.fans[2].confirmed = true;
        assert!(s.request().is_none());
    }

    #[test]
    fn unmatched_fans_need_channels_and_a_temperature() {
        let mut s = import();
        assert!(!s.fans[0].choose && s.fans[1].choose);
        assert_eq!(s.fans[1].problem, "", "the user can replace the sensor");
        assert_eq!(s.fans[1].missing, ["old"]);
        s.fans[1].confirmed = true;
        assert!(s.request().is_none());
        (s.fans[1].control, s.fans[1].rpm) = ("c9".into(), "f9".into());
        assert!(s.request().is_none());
        s.temperatures.insert("old".into(), "cpu".into());
        assert_eq!(s.request().unwrap()["temperatures"]["old"], "cpu");
    }

    #[test]
    fn the_suggested_name_is_free() {
        let used = json!({"profiles": [{"name": "FanControl"}, {"name": "FanControl 2"}]});
        assert_eq!(free_name(&used), "FanControl 3");
        assert_eq!(free_name(&Value::Null), "FanControl");
    }

    #[test]
    fn the_report_leaves_out_what_the_user_skipped() {
        let reply = json!({"skipped": [{"name": "A", "reason": "Not confirmed"},
            {"name": "B", "reason": "Looks like a pump"}],
            "not_ready": [{"control_id": "c0", "reason": "test missing"}], "notes": ["n"]});
        assert_eq!(
            report(&reply),
            ["B: Looks like a pump", "c0: test missing", "n"]
        );
    }
}
