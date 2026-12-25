//! First-run setup in four short steps: find devices and install what they
//! need, let each one light up once, pick an effect, name the fans. It covers
//! the window until the service reports it as done, then the tour takes over.
//! Naming controls nothing; making a fan turn faster to find it asks for the
//! safety notice first, as on the Cooling page.

use crate::ctx::Ctx;
use crate::devices::{report_url, setup_row};
use crate::i18n::t;
use crate::prefs;
use crate::ui::{
    Access, Cooling, FanList, Lighting, Onboarding, SetupState, Shell, Tour, WizardDevice,
};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

/// Remembers a finished setup, so that the window need not wait for the
/// service to know which of its two faces to show first.
const DONE: &str = "setup-complete.json";
/// How long a starting service, and then its first scan, may take before the
/// setup speaks of a problem.
const PATIENCE: Duration = Duration::from_secs(10);
/// Remembers that the user has seen their fans in the fan step. Setups finished
/// before it existed lack the note and get this one step once.
const FANS_ASKED: &str = "fans-asked.json";
/// The motherboard's fans may take a while after the start. Later the step
/// would interrupt someone at work, so it waits for the next start.
const FAN_TRIES: u32 = 10;
const FAN_PAUSE: Duration = Duration::from_secs(3);
/// Length of the service's light test.
const PULSE: Duration = Duration::from_millis(2400);

const COOLING_PAGE: i32 = 3;

const DEVICES_STEP: i32 = 0;
const TEST_STEP: i32 = 1;
const EFFECT_STEP: i32 = 2;
const FANS_STEP: i32 = 3;

#[derive(Default)]
struct State {
    /// Bridges the time until the next poll, or holds without a service.
    closed: bool,
    /// Devices the user does not want to set up.
    skipped: BTreeSet<String>,
    tests: Vec<Test>,
    test: usize,
    pulse: slint::Timer,
    patience: slint::Timer,
}

type Shared = Rc<RefCell<State>>;

/// A device whose light can be tried.
#[derive(Debug, Clone, PartialEq)]
struct Test {
    id: String,
    name: String,
    kind: String,
    usb: Option<(u64, u64)>,
}

/// Whether the setup covers the window. Until the service has answered, the
/// note from the last time counts.
fn wanted(closed: bool, done_before: bool, onboarding: &Value) -> bool {
    !closed
        && match onboarding["completed"].as_bool() {
            Some(completed) => !completed,
            None => !done_before,
        }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// What the first step shows.
#[derive(Default)]
struct Found {
    rows: Vec<WizardDevice>,
    /// Setup keys that one click on the main button sets up.
    install: Vec<String>,
    /// Bytes that click downloads.
    download: u64,
    /// Names of devices freeRGB knows but cannot control.
    unsupported: Vec<String>,
}

fn found(devices: &Value, setup: &Value, skipped: &BTreeSet<String>) -> Found {
    let mut out = Found::default();
    let ready = |id: &str| list(devices).any(|d| d["info"]["id"] == id);
    // A failed card says more than its device, and can be tried again.
    let failed =
        |id: &Value| list(&setup["cards"]).any(|c| c["phase"] == "failed" && c["engine_id"] == *id);
    for device in list(devices) {
        let info = &device["info"];
        if failed(&info["id"]) {
            continue;
        }
        out.rows.push(WizardDevice {
            name: text(&info["name"]).into(),
            kind: text(&info["kind"]).into(),
            state: if device["status"] == "Connected" {
                SetupState::Ready
            } else {
                SetupState::Failed
            },
            hint: match &device["status"] {
                Value::Object(fault) => fault.values().next().map(text).unwrap_or_default().into(),
                Value::String(s) if s == "Connected" => "".into(),
                _ => t("devices.status.disconnected").into(),
            },
            untested: device["hardware_verified"] == false,
            chosen: true,
            progress: -1.0,
            ..WizardDevice::default()
        });
    }
    let mut modules = BTreeSet::new();
    for card in list(&setup["cards"]) {
        if card["phase"] == "unsupported" {
            out.unsupported.push(text(&card["name"]).to_owned());
            continue;
        }
        // Shown as a device already.
        if card["phase"] != "failed" && card["engine_id"].as_str().is_some_and(ready) {
            continue;
        }
        let Some(row) = setup_row(card) else {
            continue;
        };
        let key = row.key.to_string();
        let chosen = !skipped.contains(&key);
        let state = match text(&card["phase"]) {
            "ready" => SetupState::Ready,
            "detected" => SetupState::New,
            "failed" | "not_connected" => SetupState::Failed,
            _ => SetupState::Working,
        };
        if chosen && (row.can_start || row.can_retry) {
            if card["installed"] != true && modules.insert(text(&card["module"]).to_owned()) {
                out.download += card["download_size"].as_u64().unwrap_or(0);
            }
            out.install.push(key);
        }
        out.rows.push(WizardDevice {
            key: row.key,
            name: row.name,
            kind: row.kind,
            state,
            // A new device says no more than that it is untested.
            hint: match state {
                SetupState::Failed => row.hint,
                // The progress bar already says that it is downloading.
                SetupState::Working if row.progress < 0.0 => row.phase,
                _ => "".into(),
            },
            untested: card["hardware_verified"] == false,
            chosen,
            progress: row.progress,
        });
    }
    out
}

/// Connected devices with light, in the order of the list.
fn testable(devices: &Value) -> Vec<Test> {
    list(devices)
        .filter(|d| d["status"] == "Connected" && d["leds"].as_u64().unwrap_or(0) > 0)
        .map(|d| {
            let info = &d["info"];
            Test {
                id: text(&info["id"]).to_owned(),
                name: text(&info["name"]).to_owned(),
                kind: text(&info["kind"]).to_owned(),
                usb: info["usb_vid"].as_u64().zip(info["usb_pid"].as_u64()),
            }
        })
        .collect()
}

pub fn init(ctx: &Ctx) {
    let state = Shared::default();
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    if wanted(false, prefs::read(DONE), &Value::Null) {
        open(ctx, &state);
    }

    let (c, s) = (ctx.clone(), state.clone());
    g.on_choose(move |key, chosen| {
        {
            let skipped = &mut s.borrow_mut().skipped;
            if chosen {
                skipped.remove(key.as_str());
            } else {
                skipped.insert(key.into());
            }
        }
        show_devices(&c, &s);
    });
    let (c, s) = (ctx.clone(), state.clone());
    g.on_install(move || {
        let keys = found(
            &c.slice("devices"),
            &c.slice("modules_setup"),
            &s.borrow().skipped,
        )
        .install;
        c.act("modules.setup.retry", json!({ "keys": keys }), "");
    });
    let c = ctx.clone();
    g.on_cancel(move || c.act("modules.setup.cancel", Value::Null, ""));
    let c = ctx.clone();
    g.on_reload(move || c.act("modules.catalog.refresh", Value::Null, ""));

    let (c, s) = (ctx.clone(), state.clone());
    g.on_next(move || {
        let step = c.ui().global::<Onboarding>().get_step();
        match step {
            DEVICES_STEP => {
                let tests = testable(&c.slice("devices"));
                // Other software or the user keeps the light away from freeRGB.
                let blocked = !c.ui().global::<Shell>().get_banner().is_empty();
                if tests.is_empty() {
                    show_fans(&c);
                } else if blocked {
                    show_effects(&c);
                } else {
                    s.borrow_mut().tests = tests;
                    c.ui().global::<Onboarding>().set_step(TEST_STEP);
                    show_test(&c, &s, 0);
                }
            }
            TEST_STEP => {
                let next = s.borrow().test + 1;
                show_test(&c, &s, next);
            }
            EFFECT_STEP => show_fans(&c),
            _ => finish(&c, &s),
        }
    });
    let (c, s) = (ctx.clone(), state.clone());
    g.on_pulse(move || pulse(&c, &s));
    let c = ctx.clone();
    g.on_skip_tests(move || show_effects(&c));
    let (c, s) = (ctx.clone(), state.clone());
    g.on_close(move || close(&c, &s));

    let (c, s) = (ctx.clone(), state.clone());
    g.on_run_again(move || {
        let s = s.clone();
        c.call(
            "onboarding.reset",
            Value::Null,
            move |ctx, reply| match reply {
                Ok(_) => open(ctx, &s),
                Err(error) => ctx.fail(&error),
            },
        );
    });
    let c = ctx.clone();
    g.on_revoke(move || c.act("safety.revoke", Value::Null, ""));

    ctx.on_slice(move |ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Onboarding>();
        match slice {
            "onboarding" => {
                g.set_acknowledged(value["safety_acknowledged"] == true);
                let known = value["completed"].is_boolean();
                if known && !g.get_known() {
                    // From here on the first scan may take its time.
                    be_patient(ctx, &state);
                    if value["completed"] == true && !prefs::read::<bool>(FANS_ASKED) {
                        look_for_fans(ctx, FAN_TRIES);
                    }
                }
                g.set_known(known);
                if value["completed"] == true {
                    state.borrow_mut().closed = false;
                    remember(true);
                }
                let active = wanted(state.borrow().closed, prefs::read(DONE), value);
                if active && !g.get_active() {
                    open(ctx, &state);
                } else if !active && !g.get_alone() {
                    g.set_active(false);
                }
            }
            "devices" | "modules_setup" if g.get_active() => show_devices(ctx, &state),
            _ => {}
        }
    });
}

fn remember(done: bool) {
    if prefs::read::<bool>(DONE) != done {
        // Without the note the window only waits for the service next time.
        let _ = prefs::write(DONE, &done);
    }
}

fn open(ctx: &Ctx, state: &Shared) {
    {
        let mut s = state.borrow_mut();
        s.closed = false;
        s.skipped.clear();
    }
    remember(false);
    let ui = ctx.ui();
    // The effects of the last step are only drawn for the lighting page.
    ui.global::<Shell>().set_page(0);
    ctx.set_page(0);
    let g = ui.global::<Onboarding>();
    g.set_alone(false);
    g.set_step(DEVICES_STEP);
    g.set_active(true);
    be_patient(ctx, state);
    show_devices(ctx, state);
}

/// Asks for the fans of a setup that was finished before it did.
fn look_for_fans(ctx: &Ctx, tries: u32) {
    let Some(tries) = tries.checked_sub(1) else {
        return;
    };
    ctx.call("cooling.bindings.get", Value::Null, move |ctx, bindings| {
        ctx.call("cooling.hwmon.get", Value::Null, move |ctx, hwmon| {
            ctx.call(
                "cooling.channels.list",
                Value::Null,
                move |ctx, channels| {
                    // Without the names every fan would seem to lack one.
                    if let (Ok(bindings), Ok(channels)) = (bindings, channels) {
                        let hwmon = hwmon.unwrap_or_default();
                        if crate::cooling::unnamed_fan(&channels, &bindings, &hwmon) {
                            ask_for_fans(ctx);
                            return;
                        }
                    }
                    let c = ctx.clone();
                    slint::Timer::single_shot(FAN_PAUSE, move || look_for_fans(&c, tries));
                },
            );
        });
    });
}

/// The fan step alone, unless something else covers the window.
fn ask_for_fans(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    if g.get_active()
        || ui.global::<Tour>().get_active()
        || ui.global::<Cooling>().get_notice_open()
    {
        return;
    }
    g.set_alone(true);
    show_fans(ctx);
    g.set_active(true);
}

fn be_patient(ctx: &Ctx, state: &Shared) {
    ctx.ui().global::<Onboarding>().set_waiting(true);
    let c = ctx.clone();
    state
        .borrow()
        .patience
        .start(slint::TimerMode::SingleShot, PATIENCE, move || {
            c.ui().global::<Onboarding>().set_waiting(false);
        });
}

/// Goes on with the tour of the app after the last step.
fn finish(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    ui.global::<FanList>().invoke_done();
    let alone = ui.global::<Onboarding>().get_alone();
    close(ctx, state);
    if !alone {
        crate::tour::start(ctx);
    }
}

/// Ends the setup, finished or not. Works without the service too.
fn close(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    if g.get_step() == FANS_STEP && ui.global::<FanList>().get_moving().row_count() > 0 {
        // Without the note the step only comes once more.
        let _ = prefs::write(FANS_ASKED, &true);
    }
    g.set_active(false);
    ctx.set_page(ui.global::<Shell>().get_page());
    if g.get_alone() {
        g.set_alone(false);
        return;
    }
    state.borrow_mut().closed = true;
    // The setup has shown the missing rights; no dialog on top.
    if !ui.global::<Access>().get_names().is_empty() {
        ui.global::<Access>().set_asked(true);
    }
    ctx.call("modules.setup.complete", Value::Null, |_, _| {});
    ctx.call("onboarding.complete", Value::Null, |ctx, reply| {
        if let Err(error @ CallError::Rpc { .. }) = reply {
            ctx.fail(&error);
        }
    });
}

fn show_devices(ctx: &Ctx, state: &Shared) {
    let setup = ctx.slice("modules_setup");
    let found = found(&ctx.slice("devices"), &setup, &state.borrow().skipped);
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    if !g.get_devices().iter().eq(found.rows.iter().cloned()) {
        g.set_devices(ModelRc::new(VecModel::from(found.rows)));
    }
    g.set_can_install(!found.install.is_empty());
    g.set_download(if found.download > 0 {
        format!("{:.1} MB", found.download as f64 / 1e6).into()
    } else {
        "".into()
    });
    g.set_working(setup["job"]["running"] == true);
    g.set_unsupported(found.unsupported.join(", ").into());
    let catalog = text(&setup["catalog"]["state"]);
    g.set_searching(matches!(catalog, "none" | "loading"));
    g.set_unreachable(catalog == "error");
}

/// Shows the test of one device, or the next step after the last one.
fn show_test(ctx: &Ctx, state: &Shared, index: usize) {
    let (test, count) = {
        let mut s = state.borrow_mut();
        s.test = index;
        (s.tests.get(index).cloned(), s.tests.len())
    };
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    let Some(test) = test else {
        show_effects(ctx);
        return;
    };
    g.set_test_name(test.name.as_str().into());
    g.set_test_kind(test.kind.as_str().into());
    g.set_test_report(report_url(&test.name, test.usb).into());
    g.set_test_index(index as i32);
    g.set_test_count(count as i32);
    g.set_test_failed(false);
    pulse(ctx, state);
}

/// The fans, or why there are none: this step never drops out by itself.
fn show_fans(ctx: &Ctx) {
    // Their state is only fetched for the Cooling page.
    ctx.set_page(COOLING_PAGE);
    ctx.ui().global::<Onboarding>().set_step(FANS_STEP);
}

fn show_effects(ctx: &Ctx) {
    let ui = ctx.ui();
    // The choice is for all devices, whatever the lighting page edited last.
    ui.global::<Lighting>().invoke_select_target(0);
    ui.global::<Onboarding>().set_step(EFFECT_STEP);
}

fn pulse(ctx: &Ctx, state: &Shared) {
    let s = state.borrow();
    let Some(test) = s.tests.get(s.test) else {
        return;
    };
    ctx.ui().global::<Onboarding>().set_testing(true);
    let c = ctx.clone();
    s.pulse.start(slint::TimerMode::SingleShot, PULSE, move || {
        c.ui().global::<Onboarding>().set_testing(false);
    });
    ctx.call(
        "modules.light_test",
        json!({ "devices": [test.id] }),
        |ctx, reply| {
            if let Err(error) = reply {
                let ui = ctx.ui();
                ui.global::<Onboarding>().set_testing(false);
                ui.global::<Onboarding>().set_test_failed(true);
                ctx.fail(&error);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_the_window_only_while_setup_is_unfinished() {
        assert!(wanted(false, false, &json!({"completed": false})));
        assert!(wanted(false, true, &json!({"completed": false})));
        assert!(!wanted(true, false, &json!({"completed": false})));
        assert!(!wanted(false, false, &json!({"completed": true})));
    }

    #[test]
    fn without_an_answer_only_the_first_start_shows_the_setup() {
        assert!(wanted(false, false, &Value::Null));
        assert!(!wanted(false, true, &Value::Null));
        assert!(!wanted(true, false, &Value::Null));
    }

    fn card(key: &str, module: Value, phase: &str) -> Value {
        json!({
            "key": key, "name": key, "module": module, "phase": phase,
            "download_size": 1_000_000, "hardware_verified": false,
        })
    }

    #[test]
    fn a_shared_module_is_downloaded_once_and_only_for_chosen_devices() {
        let setup = json!({"cards": [
            card("a", json!("razer"), "detected"),
            card("b", json!("razer"), "detected"),
            card("c", json!("wooting"), "detected"),
            card("d", Value::Null, "unsupported"),
        ]});
        let all = found(&Value::Null, &setup, &BTreeSet::new());
        assert_eq!(all.install, ["a", "b", "c"]);
        assert_eq!(all.download, 2_000_000);
        assert_eq!(all.unsupported, ["d"]);
        assert!(all.rows.iter().all(|row| row.untested && row.chosen));

        let some = found(&Value::Null, &setup, &BTreeSet::from(["c".to_owned()]));
        assert_eq!(some.install, ["a", "b"]);
        assert_eq!(some.download, 1_000_000);
        assert_eq!(some.rows.len(), 3, "still listed");
    }

    #[test]
    fn a_device_that_was_set_up_is_listed_once() {
        let devices = json!([{
            "info": {"id": "module:razer:1", "name": "Cobra", "kind": "Mouse"},
            "status": "Connected", "leds": 2,
        }]);
        let mut done = card("a", json!("razer"), "ready");
        done["engine_id"] = json!("module:razer:1");
        done["configured"] = json!(true);
        let found = found(&devices, &json!({ "cards": [done] }), &BTreeSet::new());
        assert_eq!(found.rows.len(), 1);
        assert_eq!(found.rows[0].state, SetupState::Ready);
        assert!(found.install.is_empty());
    }

    #[test]
    fn failed_devices_can_be_tried_again_and_say_why() {
        let mut failed = card("a", json!("razer"), "failed");
        failed["error"] = json!({"code": "busy", "message": "x"});
        let found = found(
            &Value::Null,
            &json!({ "cards": [failed] }),
            &BTreeSet::new(),
        );
        assert_eq!(found.install, ["a"]);
        assert_eq!(found.rows[0].hint, t("setup.err.busy").as_str());
    }

    #[test]
    fn only_connected_devices_with_light_are_tested() {
        let device = |id: &str, status: Value, leds: u32| json!({"info": {"id": id}, "status": status, "leds": leds});
        let tests = testable(&json!([
            device("a", json!("Connected"), 4),
            device("b", json!("Connected"), 0),
            device("c", json!({"Faulted": "x"}), 4),
        ]));
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0].id, "a");
    }
}
