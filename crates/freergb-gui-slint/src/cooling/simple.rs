//! The Cooling page for everyone, and the step of the first-run setup before
//! it: the user names the fans, then picks how loud each may get. Rules and
//! limits stay with the daemon; `named` holds the decisions.

use super::fans::state_label;
use super::named::{self, Facts, Fan, Run, Want};
use super::{connected, curve, locked, Shared, State};
use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::models::{keep_list, set_model};
use crate::ui::{Access, Cooling, FanList, FanRow};
use freergb_control::channels::{ChannelBindings, LINK_HUB};
use freergb_control::FanCurve;
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model};
use std::collections::BTreeSet;

/// Pages of the Cooling page.
const FANS: i32 = 0;
const CURVE: i32 = 2;

/// What waits for the accepted safety notice.
#[derive(Clone, Debug)]
pub enum After {
    Choose(Vec<String>, Want),
    Identify(String),
}

/// A change on Windows. It takes several steps, each confirmed by Windows.
pub struct Change {
    ids: Vec<String>,
    want: Want,
    /// Sessions that were asked to stop.
    stopped: BTreeSet<String>,
    /// The fan being tested and its job.
    test: Option<(String, u64)>,
    /// A reply is on its way.
    calling: bool,
    /// Tests of this change, including the running one.
    tests: usize,
    /// "Front (2 / 3)" while tests run.
    progress: String,
}

impl Change {
    /// What the user has asked for, shown until the service has answered.
    fn preview(&self, fan: &Fan) -> Run {
        if fan.pump || !self.ids.contains(&fan.id) {
            return fan.run.clone();
        }
        match &self.want {
            Want::Board => Run::Board,
            Want::Full => Run::Fixed(100.0),
            Want::Curve(curve, _) => Run::Curve(curve.clone(), String::new()),
        }
    }
}

#[derive(Default)]
pub struct Simple {
    /// Names that are not in the daemon's state yet.
    config: Option<ChannelBindings>,
    saving: u32,
    /// The user does not want to name these.
    skipped: BTreeSet<String>,
    /// Fans that have turned once; a pause does not make them go away.
    seen: BTreeSet<String>,
    /// Role picked before the fan has a name.
    roles: std::collections::BTreeMap<String, bool>,
    open: Option<String>,
    /// Asked to spin faster; the service has not shown the job yet.
    asked: BTreeSet<String>,
    /// A name being typed; it counts without a confirmation.
    draft: Option<(String, String)>,
    /// Whether the names are being edited; unknown until the fans are.
    naming: Option<bool>,
    /// The only fan being renamed.
    single: Option<String>,
    /// No fan had a name, so every one needs an answer.
    first: bool,
    after: Option<After>,
    change: Option<Change>,
    /// Lose their name as soon as the BIOS has them back.
    leaving: BTreeSet<String>,
}

fn config(ctx: &Ctx, state: &State) -> ChannelBindings {
    state.simple.config.clone().unwrap_or_else(|| {
        serde_json::from_value(ctx.slice("cooling_bindings")["config"].clone()).unwrap_or_default()
    })
}

fn all(ctx: &Ctx, state: &State) -> Vec<Fan> {
    named::fans(&Facts {
        channels: &ctx.slice("cooling_channels"),
        bindings: &config(ctx, state),
        hwmon: &ctx.slice("hwmon"),
        background: &ctx.slice("cooling_background"),
        sessions: &ctx.slice("cooling_session"),
        support: &ctx.slice("cooling_support"),
    })
}

fn find(ctx: &Ctx, state: &State, id: &str) -> Option<Fan> {
    all(ctx, state).into_iter().find(|fan| fan.id == id)
}

fn curves(ctx: &Ctx) -> Vec<(String, FanCurve)> {
    named::own_curves(&ctx.slice("curves"))
}

fn processor(ctx: &Ctx, kernel: bool) -> Option<String> {
    named::processor(
        &ctx.slice("hwmon"),
        &ctx.slice("monitoring_sensors"),
        kernel,
    )
}

/// The choice for one fan: texts, and which one describes it now.
fn options(fan: &Fan, curves: &[(String, FanCurve)]) -> (Vec<String>, i32) {
    if fan.read_only() {
        return (Vec::new(), -1);
    }
    let mut texts = vec![t("cooling.simple.auto")];
    let mut now = named::choice(&fan.run, curves);
    if fan.pump {
        if fan.kernel() {
            texts.push("100 %".into());
        }
        now = match fan.run {
            Run::Board => Some(0),
            Run::Fixed(percent) if percent >= 100.0 => Some(1),
            _ => None,
        };
    } else {
        texts.extend(named::PRESETS.map(t));
        texts.extend(
            curves
                .iter()
                .map(|(name, _)| tf("cooling.fanModel.curveValue", &[("p0", name)])),
        );
    }
    if now.is_none() {
        now = Some(texts.len());
        texts.push(match fan.run {
            Run::Fixed(percent) => tf(
                "cooling.fanModel.valueFixed",
                &[("p0", &curve::short(percent))],
            ),
            _ => t("cooling.fanModel.customCurve"),
        });
    }
    if !fan.pump {
        texts.push(format!("{} …", t("cooling.fanModel.customCurve")));
    }
    // Some languages have these in lower case, for the middle of a sentence.
    let texts = texts.into_iter().map(|text| {
        let mut chars = text.chars();
        let first = chars.next().into_iter().flat_map(char::to_uppercase);
        first.chain(chars).collect()
    });
    (texts.collect(), now.map_or(-1, |i| i as i32))
}

/// Names to pick with one click.
struct Names {
    all: Vec<String>,
    /// Names in use, in lower case, with their fan.
    given: Vec<(String, String)>,
}

impl Names {
    /// A name that another fan has gets its number before the click, not after.
    fn offer(&self, fan: &Fan) -> Vec<String> {
        let taken = |name: &str| {
            let mut given = self.given.iter();
            given.any(|(id, other)| *id != fan.id && other == name)
        };
        let names = self.all.iter();
        names.map(|name| named::unique(name, taken)).collect()
    }
}

fn row(
    fan: &Fan,
    state: &State,
    names: &Names,
    curves: &[(String, FanCurve)],
    idle: bool,
    old: Option<FanRow>,
) -> FanRow {
    let (texts, choice) = options(fan, curves);
    let speed = fan
        .speed
        .map_or("–".to_owned(), |speed| format!("{speed:.0} RPM"));
    FanRow {
        id: fan.id.as_str().into(),
        title: fan.title().into(),
        name: fan.name.clone().unwrap_or_default().into(),
        speed: speed.into(),
        pump: is_pump(state, fan),
        read_only: fan.read_only(),
        skipped: fan.name.is_none() && state.simple.skipped.contains(&fan.id),
        open: state.simple.open.as_ref() == Some(&fan.id),
        identifying: fan.identifying || state.simple.asked.contains(&fan.id),
        can_identify: idle && fan.writable && (fan.kernel() || fan.tach.is_some()),
        fault: if fan.fault.is_empty() {
            "".into()
        } else {
            state_label("faulted").into()
        },
        reason: fan.fault.as_str().into(),
        busy: !idle || !fan.writable,
        choice,
        options: keep_list(old.as_ref().map(|row| row.options.clone()), texts),
        suggestions: keep_list(old.map(|row| row.suggestions), names.offer(fan)),
        fitting: if fan.name.is_none() {
            named::fitting(&fan.label, &t("cooling.role.pump")).map_or(-1, |i| i as i32)
        } else {
            -1
        },
    }
}

fn sounds_like_pump(name: &str) -> bool {
    named::sounds_like_pump(name, &t("cooling.role.pump"))
}

/// Fans that need an answer now, in the order they are shown.
fn moving<'a>(state: &State, fans: &'a [Fan]) -> (Vec<&'a Fan>, Vec<&'a Fan>) {
    fans.iter()
        .partition(|fan| state.simple.seen.contains(&fan.id) || fan.listed())
}

fn unanswered(state: &State, fan: &Fan) -> bool {
    let typed = |(id, name): &(String, String)| *id == fan.id && !name.trim().is_empty();
    fan.name.is_none()
        && !state.simple.skipped.contains(&fan.id)
        && !state.simple.draft.as_ref().is_some_and(typed)
}

pub fn show(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<FanList>();
    let fans = all(ctx, state);
    let curves = curves(ctx);
    let spinning = fans.iter().filter(|f| f.spinning() && !f.identifying);
    state.simple.seen.extend(spinning.map(|f| f.id.clone()));

    let known =
        ctx.slice("cooling_channels").is_array() && ctx.slice("cooling_bindings").is_object();
    if state.simple.naming.is_none() && known && !fans.is_empty() {
        let first = !fans.iter().any(Fan::listed);
        state.simple.first = first;
        state.simple.naming = Some(first);
    }
    let (moving, still) = moving(state, &fans);
    // The first one without an answer is open from the start.
    if state.simple.naming == Some(true) && state.simple.first && state.simple.open.is_none() {
        let next = moving.iter().find(|fan| unanswered(state, fan));
        state.simple.open = next.map(|fan| fan.id.clone());
    }

    let applying = ctx.slice("cooling_background")["apply"]["state"] == "applying";
    let idle = connected(ctx) && state.simple.change.is_none() && !applying;
    let progress = state.simple.change.as_ref().map_or("", |c| &c.progress);
    let given = fans.iter().filter_map(|fan| {
        let name = fan.name.as_ref()?.to_lowercase();
        Some((fan.id.clone(), name))
    });
    let names = Names {
        // `named::fitting` counts on this order.
        all: vec![
            "CPU".into(),
            t("cooling.simple.front"),
            t("cooling.simple.back"),
            t("cooling.simple.top"),
            t("cooling.role.pump"),
        ],
        given: given.collect(),
    };
    let rows = |fans: Vec<&Fan>, old: &slint::ModelRc<FanRow>| -> Vec<FanRow> {
        fans.into_iter()
            .enumerate()
            .map(|(i, fan)| row(fan, state, &names, &curves, idle, old.row_data(i)))
            .collect()
    };
    // The facts decide which fans are listed, the wish what they show.
    let mut wished: Vec<Fan> = fans.iter().filter(|f| f.listed()).cloned().collect();
    if let Some(change) = &state.simple.change {
        for fan in &mut wished {
            fan.run = change.preview(fan);
        }
    }
    let listed: Vec<&Fan> = wished.iter().collect();
    let steerable: Vec<_> = listed
        .iter()
        .filter(|fan| !fan.pump && !fan.read_only())
        .collect();
    let mut common = steerable
        .iter()
        .map(|fan| named::choice(&fan.run, &curves).filter(|i| *i <= named::PRESETS.len()));
    let first = common.next().flatten();
    let same = first.filter(|i| common.all(|other| other == Some(*i)));
    g.set_common(same.map_or(-1, |i| i as i32));
    g.set_show_common(steerable.len() > 1);
    g.set_idle(idle && steerable.iter().all(|fan| fan.writable));

    let left = moving.iter().filter(|fan| unanswered(state, fan)).count();
    g.set_answered((moving.len() - left) as i32);
    g.set_ready(left == 0);
    g.set_must_answer(state.simple.first);
    g.set_any(!fans.is_empty());
    let starting = ctx
        .slice("providers")
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["status"] == "starting");
    g.set_searching(fans.is_empty() && connected(ctx) && (!known || starting));
    let hub_in_use = ctx
        .slice("providers")
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["id"] == LINK_HUB && p["reason"] == "in_use");
    g.set_hub_in_use(hub_in_use);
    g.set_hub_shown(!hub_in_use && listed.iter().any(|fan| fan.read_only()));
    g.set_kernel(ctx.slice("hwmon")["started"] == true);
    g.set_naming(state.simple.naming == Some(true));
    g.set_progress(
        if !progress.is_empty() {
            format!("{progress}: {}", t("cooling.simple.testing"))
        } else if applying || state.simple.change.is_some() {
            t("cooling.fanOverview.applyingYourFanSettingsConfirmTheWindows")
        } else {
            String::new()
        }
        .into(),
    );
    // Linux keeps the fans closed until the user allows it.
    let closed: Vec<_> = moving
        .iter()
        .filter(|fan| !fan.writable && !fan.read_only() && crate::access::covers_fans(fan.chip()))
        .map(|fan| fan.title())
        .collect();
    ui.global::<Access>().set_fans(closed.join(", ").into());

    let single = state.simple.single.as_ref();
    let single = single.and_then(|id| fans.iter().find(|fan| fan.id == *id));
    g.set_single(single.map_or("", |fan| fan.title()).into());
    let (moving, still) = match single {
        Some(fan) => (vec![fan], Vec::new()),
        None => (moving, still),
    };
    let old = g.get_rows();
    set_model(&old, rows(listed, &old), |m| g.set_rows(m));
    let old = g.get_moving();
    set_model(&old, rows(moving, &old), |m| g.set_moving(m));
    let old = g.get_still();
    set_model(&old, rows(still, &old), |m| g.set_still(m));
}

/// Saves the name of a fan, or takes it away.
fn rename(
    ctx: &Ctx,
    state: &mut State,
    shared: &Shared,
    fan: &Fan,
    name: Option<&str>,
    pump: bool,
) {
    let mut next = config(ctx, state);
    named::rename(&mut next, fan, name, pump);
    state.simple.roles.remove(&fan.id);
    state.simple.config = Some(next.clone());
    state.simple.saving += 1;
    let shared = shared.clone();
    ctx.call(
        "cooling.bindings.save",
        json!({ "config": next }),
        move |ctx, reply| {
            let mut s = shared.borrow_mut();
            s.simple.saving -= 1;
            if let Err(error) = reply {
                s.simple.config = None;
                ctx.fail(&error);
            }
            show(ctx, &mut s);
        },
    );
}

/// Opens the next fan that still needs an answer.
fn open_next(ctx: &Ctx, state: &mut State) {
    let fans = all(ctx, state);
    let (moving, _) = moving(state, &fans);
    let next = moving.iter().find(|fan| unanswered(state, fan));
    state.simple.open = next.map(|fan| fan.id.clone());
}

fn close_names(state: &mut State) {
    state.simple.naming = Some(false);
    state.simple.first = false;
    state.simple.open = None;
    state.simple.single = None;
}

/// Goes on after one fan has its answer: to the next one, or back to the list
/// if only this one was to be renamed.
fn answered(ctx: &Ctx, state: &mut State) {
    if state.simple.single.is_some() {
        close_names(state);
    } else {
        open_next(ctx, state);
    }
}

/// The switch in the row, or what the header's own name suggests.
fn is_pump(state: &State, fan: &Fan) -> bool {
    let known = state.simple.roles.get(&fan.id).copied();
    known.unwrap_or(if fan.name.is_some() {
        fan.pump
    } else {
        sounds_like_pump(&fan.label)
    })
}

/// Saves what was typed before the row closes.
fn keep_draft(ctx: &Ctx, state: &mut State, shared: &Shared) {
    let Some((id, name)) = state.simple.draft.take() else {
        return;
    };
    if let Some(fan) = find(ctx, state, &id) {
        let pump = is_pump(state, &fan);
        give_name(ctx, state, shared, &id, &name, pump);
    }
}

fn give_name(ctx: &Ctx, s: &mut State, shared: &Shared, id: &str, wish: &str, pump: bool) {
    let fans = all(ctx, s);
    let Some(fan) = fans.iter().find(|fan| fan.id == id) else {
        return;
    };
    let wish: String = wish.chars().filter(|c| !c.is_control()).collect();
    if !wish.trim().is_empty() {
        let name = named::unique(wish.trim(), |name| {
            fans.iter()
                .filter(|other| other.id != fan.id)
                .filter_map(|other| other.name.as_ref())
                .any(|other| other.to_lowercase() == name)
        });
        if fan.name.as_ref() != Some(&name) || fan.pump != pump || fan.right_tach.is_some() {
            rename(ctx, s, shared, fan, Some(&name), pump);
            // A pump must not follow the curve of a fan. Linux does this
            // in the daemon already.
            if pump && !fan.pump && fan.run != Run::Board && !fan.kernel() {
                choose(ctx, s, shared, vec![fan.id.clone()], Want::Board);
            }
            // The Windows service watches the speed sensor it was given.
            if let (Run::Curve(curve, _), false, false, true) =
                (&fan.run, pump, fan.kernel(), fan.right_tach.is_some())
            {
                let want = Want::Curve(curve.clone(), None);
                choose(ctx, s, shared, vec![fan.id.clone()], want);
            }
        }
        s.simple.skipped.remove(id);
        s.simple.leaving.remove(id);
    }
}

fn no_temperature(ctx: &Ctx) {
    ctx.toast_error(&t(
        "cooling.sensorsSection.noConnectedDeviceCurrentlyReportsATemperature",
    ));
}

fn identify(ctx: &Ctx, state: &mut State, shared: &Shared, id: &str) {
    let Some(fan) = find(ctx, state, id) else {
        return;
    };
    if locked(ctx) {
        state.simple.after = Some(After::Identify(id.to_owned()));
        open_notice(ctx);
        return;
    }
    if fan.identifying || state.simple.asked.contains(id) {
        return;
    }
    if fan.kernel() {
        let params = json!({ "channel_id": fan.native });
        spin(ctx, state, shared, id, "cooling.hwmon.identify", params);
        return;
    }
    let Some((_, rpm)) = &fan.tach else { return };
    let Some(temperature) = processor(ctx, false) else {
        no_temperature(ctx);
        return;
    };
    let params = json!({ "mode": "identify", "control_id": fan.native,
        "temperature_id": temperature, "rpm_id": rpm, "confirmed_fan": false });
    spin(ctx, state, shared, id, "cooling.sessions.start", params);
}

/// Starts the test and locks its button until the polled state shows the job.
fn spin(ctx: &Ctx, state: &mut State, shared: &Shared, id: &str, method: &str, params: Value) {
    state.simple.asked.insert(id.to_owned());
    show(ctx, state);
    let (id, shared) = (id.to_owned(), shared.clone());
    ctx.call(method, params, move |ctx, reply| {
        if reply.is_ok() {
            // A job that ended between two polls never shows up.
            let c = ctx.clone();
            let wait = std::time::Duration::from_secs(5);
            slint::Timer::single_shot(wait, move || unlock(&c, &shared, &id));
            return;
        }
        unlock(ctx, &shared, &id);
        match reply {
            Ok(_) | Err(CallError::Superseded) => {}
            Err(error) => ctx.fail(&error),
        }
    });
}

fn unlock(ctx: &Ctx, shared: &Shared, id: &str) {
    let mut state = shared.borrow_mut();
    if state.simple.asked.remove(id) {
        show(ctx, &mut state);
    }
}

/// Asks for the safety notice once the current handler has let go of the state.
fn open_notice(ctx: &Ctx) {
    let c = ctx.clone();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        c.ui().global::<Cooling>().invoke_notice_show(true);
    });
}

/// Lets the BIOS, a curve or full speed control these fans.
pub fn choose(ctx: &Ctx, state: &mut State, shared: &Shared, ids: Vec<String>, want: Want) {
    if want != Want::Board && locked(ctx) {
        state.simple.after = Some(After::Choose(ids, want));
        open_notice(ctx);
        return;
    }
    let fans = all(ctx, state);
    let fans: Vec<&Fan> = fans
        .iter()
        .filter(|fan| ids.contains(&fan.id) && !fan.read_only())
        .collect();
    let cpu = processor(ctx, true);
    let (kernel, service): (Vec<&Fan>, Vec<&Fan>) = fans.into_iter().partition(|fan| fan.kernel());
    for fan in kernel {
        match named::kernel_call(fan, &want, cpu.as_deref()) {
            Some((method, params)) => ctx.act(method, params, ""),
            None if fan.pump => {}
            None => return no_temperature(ctx),
        }
    }
    if !service.is_empty() && state.simple.change.is_none() {
        state.simple.change = Some(Change {
            ids: service.iter().map(|fan| fan.id.clone()).collect(),
            want,
            stopped: BTreeSet::new(),
            test: None,
            calling: false,
            tests: 0,
            progress: String::new(),
        });
        advance(ctx, state, shared);
    }
}

/// Takes the next step of a change on Windows.
fn advance(ctx: &Ctx, state: &mut State, shared: &Shared) {
    let Some(change) = state.simple.change.take() else {
        return;
    };
    state.simple.change = step(ctx, state, shared, change);
}

fn step(ctx: &Ctx, state: &State, shared: &Shared, mut change: Change) -> Option<Change> {
    let background = ctx.slice("cooling_background");
    if change.calling || background["apply"]["state"] == "applying" {
        return Some(change);
    }
    let sessions = ctx.slice("cooling_session");
    let fans = all(ctx, state);
    let fans: Vec<&Fan> = fans
        .iter()
        .filter(|fan| change.ids.contains(&fan.id))
        .collect();

    if let Some((id, job)) = &change.test {
        let state = named::jobs(&sessions).find(|j| j["job_id"] == *job);
        if state.is_none_or(named::running) {
            // Not listed yet, or still measuring.
            return Some(change);
        }
        // The result counts, not the last poll.
        let (shared, id) = (shared.clone(), id.clone());
        ctx.call("cooling.support.get", Value::Null, move |ctx, reply| {
            let mut s = shared.borrow_mut();
            let Some(fan) = find(ctx, &s, &id) else {
                s.simple.change = None;
                return;
            };
            let passed =
                reply.is_ok_and(|support| support["channels"][&fan.native]["test"] == "passed");
            if let Some(change) = &mut s.simple.change {
                change.calling = false;
                change.test = None;
                if !passed {
                    change.ids.retain(|other| *other != id);
                }
            }
            if !passed {
                ctx.toast_error(&tf("cooling.simple.testFailed", &[("name", fan.title())]));
            }
            advance(ctx, &mut s, &shared);
            show(ctx, &mut s);
        });
        change.calling = true;
        return Some(change);
    }

    let mut busy = false;
    for fan in &fans {
        let mine = |j: &&Value| named::running(j) && j["control_id"] == *fan.native;
        if named::jobs(&sessions).any(|j| mine(&j)) {
            busy = true;
            if change.stopped.insert(fan.id.clone()) {
                ctx.act(
                    "cooling.sessions.stop_channel",
                    json!({ "control_id": fan.native }),
                    "",
                );
            }
        }
    }
    if busy {
        return Some(change);
    }
    let cpu = processor(ctx, false);
    if let Want::Curve(..) = change.want {
        let support = ctx.slice("cooling_support");
        let untested = |fan: &&&Fan| {
            !fan.pump
                && fan.needs_test
                // This also covers a poll older than the finished test.
                && support["channels"][&fan.native]["test"] != "passed"
        };
        let left = fans.iter().filter(untested).count();
        if let Some(fan) = fans.iter().find(untested) {
            change.tests = change.tests.max(left);
            let number = change.tests + 1 - left;
            change.progress = format!("{} ({number} / {})", fan.title(), change.tests);
            let (Some(cpu), Some((_, rpm))) = (&cpu, &fan.tach) else {
                no_temperature(ctx);
                return None;
            };
            let params = json!({ "mode": "channel_test", "control_id": fan.native,
                "temperature_id": cpu, "rpm_id": rpm, "confirmed_fan": true });
            let (shared, id) = (shared.clone(), fan.id.clone());
            ctx.call("cooling.sessions.start", params, move |ctx, reply| {
                let mut s = shared.borrow_mut();
                match reply {
                    Ok(reply) => {
                        if let Some(change) = &mut s.simple.change {
                            change.calling = false;
                            change.test = reply["job_id"].as_u64().map(|job| (id, job));
                        }
                    }
                    Err(error) => {
                        s.simple.change = None;
                        ctx.fail(&error);
                    }
                }
                show(ctx, &mut s);
            });
            change.calling = true;
            return Some(change);
        }
    }
    change.progress.clear();
    if fans.is_empty() {
        return None;
    }
    let Some(set) = named::service_set(&background["saved"], &fans, &change.want, cpu.as_deref())
    else {
        if fans.iter().any(|fan| !fan.pump && fan.tach.is_none()) {
            ctx.toast_error(&t("cooling.pluginsSection.speedUnavailable"));
        } else {
            no_temperature(ctx);
        }
        return None;
    };
    // Nothing to ask Windows for.
    if set["channels"] == background["saved"]["channels"] {
        return None;
    }
    let shared = shared.clone();
    ctx.call("cooling.background.apply", set, move |ctx, reply| {
        if let Err(error) = reply {
            ctx.fail(&error);
            let mut s = shared.borrow_mut();
            s.simple.leaving.clear();
            s.simple.change = None;
            show(ctx, &mut s);
        } else {
            await_service(ctx, &shared);
        }
    });
    change.calling = true;
    Some(change)
}

/// Keeps the wish on screen until Windows has answered. Asks by itself, as the
/// polled state may miss a quick answer.
fn await_service(ctx: &Ctx, shared: &Shared) {
    let shared = shared.clone();
    ctx.call("cooling.background.get", Value::Null, move |ctx, reply| {
        if reply.is_ok_and(|view| view["apply"]["state"] == "applying") {
            let c = ctx.clone();
            let wait = std::time::Duration::from_millis(500);
            slint::Timer::single_shot(wait, move || await_service(&c, &shared));
            return;
        }
        let mut s = shared.borrow_mut();
        s.simple.change = None;
        show(ctx, &mut s);
    });
}

/// Follows the daemon after a new state: goes on with a change, drops names
/// that were waiting for the BIOS, runs what waited for the safety notice.
pub fn follow(ctx: &Ctx, state: &mut State, shared: &Shared, slice: &str, value: &Value) {
    match slice {
        "cooling_bindings" if state.simple.saving == 0 => state.simple.config = None,
        "cooling_background" if value["apply"]["state"] == "failed" => {
            state.simple.leaving.clear();
        }
        "onboarding" if value["safety_acknowledged"] == true => match state.simple.after.take() {
            Some(After::Choose(ids, want)) => choose(ctx, state, shared, ids, want),
            Some(After::Identify(id)) => identify(ctx, state, shared, &id),
            None => {}
        },
        _ => {}
    }
    if !state.simple.asked.is_empty() {
        for fan in all(ctx, state).iter().filter(|fan| fan.identifying) {
            state.simple.asked.remove(&fan.id);
        }
    }
    advance(ctx, state, shared);
    if !state.simple.leaving.is_empty() {
        for fan in all(ctx, state) {
            if fan.run == Run::Board && state.simple.leaving.remove(&fan.id) {
                rename(ctx, state, shared, &fan, None, false);
            }
        }
    }
}

/// The notice was closed without an answer.
pub fn forget(state: &mut State) {
    state.simple.after = None;
}

/// Opens the curve of one fan: the one it follows, or a balanced one to
/// start from.
fn edit_curve(ctx: &Ctx, state: &mut State, fan: &Fan) {
    let curves = curves(ctx);
    let (curve, sensor) = match &fan.run {
        Run::Curve(curve, sensor) => (curve.clone(), Some(sensor.clone())),
        _ => (named::preset(1), None),
    };
    state.name = None;
    state.new_name = curves
        .iter()
        .find(|(_, c)| *c == curve)
        .map(|(name, _)| name.clone())
        .unwrap_or_default();
    state.base = curve.clone();
    state.curve = curve;
    state.selected = None;
    state.drag = None;
    let sensor = sensor
        .filter(|s| !s.is_empty())
        .or_else(|| processor(ctx, fan.kernel()));
    state.fan = Some(fan.clone());
    state.source = curve::offered(state)
        .into_iter()
        .find(|s| Some(&s.id) == sensor.as_ref())
        .map(crate::sensors::Sensor::key)
        .unwrap_or_default();
    let ui = ctx.ui();
    ui.global::<Cooling>().set_fan_name(fan.title().into());
    ui.global::<Cooling>().set_tab(CURVE);
    curve::show(ctx, state);
}

/// Saves the edited curve under the fan's name and lets the fan follow it.
/// A curve that other fans use as well stays as it is for them.
pub fn save_curve(ctx: &Ctx, state: &State, shared: &Shared) {
    let Some(fan) = state.fan.clone() else { return };
    if state.curve.validate().is_err() {
        return;
    }
    let sensor = curve::offered(state)
        .into_iter()
        .find(|s| s.key() == state.source)
        .map(|s| s.id.clone());
    let want = Want::Curve(state.curve.clone(), sensor);
    let shared = shared.clone();
    let done = move |ctx: &Ctx| {
        let mut s = shared.borrow_mut();
        choose(ctx, &mut s, &shared, vec![fan.id.clone()], want);
        leave_curve(ctx, &mut s);
        show(ctx, &mut s);
    };
    // Only the sensor changed, or a preset was confirmed as it is.
    if state.curve == state.base {
        slint::Timer::single_shot(std::time::Duration::ZERO, {
            let c = ctx.clone();
            move || done(&c)
        });
        return;
    }
    let fan = state.fan.as_ref().expect("checked above");
    let shared_with_others = all(ctx, state).iter().any(|other| {
        other.id != fan.id && matches!(&other.run, Run::Curve(c, _) if *c == state.base)
    });
    let name = if state.new_name.is_empty() || shared_with_others {
        let saved = curve::saved(&ctx.slice("curves"));
        named::unique(fan.title(), |name| {
            saved.iter().any(|(other, _)| other.to_lowercase() == name)
        })
    } else {
        state.new_name.clone()
    };
    ctx.call(
        "cooling.curves.save",
        json!({ "name": name, "curve": state.curve }),
        move |ctx, reply| match reply {
            Ok(_) => done(ctx),
            Err(error) => ctx.fail(&error),
        },
    );
}

/// Back to the list. The expert page then starts with its own curve again.
fn leave_curve(ctx: &Ctx, state: &mut State) {
    state.fan = None;
    state.source.clear();
    let first = curve::saved(&ctx.slice("curves"))
        .into_iter()
        .next()
        .map(|(name, _)| name);
    curve::open(ctx, state, first);
    let ui = ctx.ui();
    ui.global::<Cooling>().set_fan_name("".into());
    ui.global::<Cooling>().set_tab(FANS);
    curve::show(ctx, state);
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<FanList>();
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_typed(move |id, name| {
        let mut state = s.borrow_mut();
        state.simple.draft = Some((id.into(), name.into()));
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_next(move |_| {
        let mut state = s.borrow_mut();
        keep_draft(&c, &mut state, &s);
        answered(&c, &mut state);
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_suggest(move |id, name| {
        let mut state = s.borrow_mut();
        state.simple.draft = None;
        // A header the board calls a pump stays one, unless the user said no.
        let fan = find(&c, &state, &id);
        let pump = sounds_like_pump(&name)
            || fan.is_some_and(|fan| sounds_like_pump(&fan.label) && is_pump(&state, &fan));
        give_name(&c, &mut state, &s, &id, &name, pump);
        answered(&c, &mut state);
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_pump(move |id, pump| {
        let mut state = s.borrow_mut();
        state.simple.roles.insert(id.to_string(), pump);
        keep_draft(&c, &mut state, &s);
        if let Some(name) = find(&c, &state, &id).and_then(|fan| fan.name) {
            give_name(&c, &mut state, &s, &id, &name, pump);
        }
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_skip(move |id| {
        let mut state = s.borrow_mut();
        let Some(fan) = find(&c, &state, &id) else {
            return;
        };
        state.simple.draft = None;
        state.simple.skipped.insert(fan.id.clone());
        if fan.run != Run::Board {
            // It keeps its place in the list until the BIOS has it back.
            state.simple.leaving.insert(fan.id.clone());
            choose(&c, &mut state, &s, vec![fan.id.clone()], Want::Board);
        } else if fan.name.is_some() {
            rename(&c, &mut state, &s, &fan, None, false);
        }
        answered(&c, &mut state);
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_open_row(move |id| {
        let mut state = s.borrow_mut();
        keep_draft(&c, &mut state, &s);
        let open = state.simple.open.as_deref() == Some(id.as_str());
        state.simple.open = (!open).then(|| id.to_string());
        // Closed by hand: do not open the next one by itself.
        if open {
            state.simple.open = Some(String::new());
        }
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_identify(move |id| {
        identify(&c, &mut s.borrow_mut(), &s, &id);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_choose(move |id, index| {
        let mut state = s.borrow_mut();
        let Some(fan) = find(&c, &state, &id) else {
            return;
        };
        let curves = curves(&c);
        let (texts, now) = options(&fan, &curves);
        let last = texts.len() as i32 - 1;
        let want = match index {
            1 if fan.pump => Some(Want::Full),
            i if i == now && !(i == last && !fan.pump) => None,
            i if i == last && !fan.pump => {
                edit_curve(&c, &mut state, &fan);
                None
            }
            i => named::chosen(i as usize, &curves),
        };
        if let Some(want) = want {
            choose(&c, &mut state, &s, vec![fan.id], want);
        }
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_choose_all(move |index| {
        let mut state = s.borrow_mut();
        let ids = all(&c, &state)
            .into_iter()
            .filter(|fan| fan.listed() && !fan.pump && !fan.read_only())
            .map(|fan| fan.id)
            .collect();
        if let Some(want) = named::chosen(index as usize, &[]) {
            choose(&c, &mut state, &s, ids, want);
        }
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_edit(move |id| {
        let mut state = s.borrow_mut();
        state.simple.naming = Some(true);
        state.simple.first = false;
        state.simple.single = find(&c, &state, &id).map(|fan| fan.id);
        state.simple.open = Some(id.into());
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_done(move || {
        let mut state = s.borrow_mut();
        keep_draft(&c, &mut state, &s);
        close_names(&mut state);
        show(&c, &mut state);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_leave_curve(move || leave_curve(&c, &mut s.borrow_mut()));
}
