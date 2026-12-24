//! Live fan control: Linux hwmon headers, sessions of the protected Windows
//! service, background curves and cooling profiles. This side only builds
//! requests from explicit clicks; limits, authorization and fail-safes belong
//! to the daemon (docs/COOLING_SAFETY.md).

use super::curve::{explain, saved, short};
use super::{ask, connected, locked, Ask, Shared, State};
use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::models::{index_of, keep_list, set_model};
use crate::ui::{Fans, HeaderRow, JobRow, Tone};
use freergb_control::FanCurve;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, SharedString};

const FIRMWARE: usize = 0;
const FIXED: usize = 1;
const CURVE: usize = 2;

/// What is connected to a header. An unknown header is never slowed down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Unknown,
    Fan,
    Pump,
}

/// Unsaved choice for one hwmon header.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub mode: usize,
    pub percent: f32,
    pub sensor: String,
    /// Saved curve; empty keeps the curve the header already follows.
    pub curve: String,
    pub role: Role,
}

/// Selection for the protected Windows service.
#[derive(Default)]
pub struct Selection {
    pub control: String,
    pub rpm: String,
    pub temperature: String,
    pub curve: String,
    /// "This is a normal fan, not a pump" for exactly this selection.
    pub confirmed: bool,
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// Translated state, or the daemon's word if there is no text for it.
pub fn state_label(state: &str) -> String {
    // A provider says "ready", a session "idle".
    let state = if state == "ready" { "idle" } else { state };
    let key = format!("cooling.state.{state}");
    let label = t(&key);
    if label == key {
        state.to_owned()
    } else {
        label
    }
}

/// `(sensor id, label)` of every hwmon temperature.
pub fn temperatures(view: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for chip in items(&view["chips"]) {
        for temp in items(&chip["temps"]) {
            let value = temp["celsius"]
                .as_f64()
                .map_or(String::new(), |c| format!(" ({c:.0} °C)"));
            out.push((
                format!("{}/temp{}", text(chip, "id"), temp["index"]),
                format!("{}: {}{value}", text(chip, "name"), text(temp, "label")),
            ));
        }
    }
    out
}

fn assignment<'a>(view: &'a Value, id: &str) -> Option<&'a Value> {
    items(&view["assignments"]).find(|a| a["channel_id"] == id)
}

fn floor(view: &Value) -> f32 {
    view["floor_percent"].as_f64().unwrap_or(40.0) as f32
}

/// The header's current setting as the daemon reports it.
fn current(view: &Value, id: &str, curves: &[(String, FanCurve)]) -> Draft {
    let mut draft = Draft {
        mode: FIRMWARE,
        percent: 60.0,
        sensor: temperatures(view)
            .first()
            .map(|s| s.0.clone())
            .unwrap_or_default(),
        curve: String::new(),
        role: Role::Unknown,
    };
    let Some(a) = assignment(view, id) else {
        return draft;
    };
    draft.role = if a["pump"] == true {
        Role::Pump
    } else {
        Role::Fan
    };
    if a["mode"] == "curve" {
        draft.mode = CURVE;
        draft.sensor = text(a, "sensor_id").to_owned();
        let running = serde_json::from_value::<FanCurve>(a["curve"].clone()).ok();
        draft.curve = curves
            .iter()
            .find(|(_, c)| Some(c) == running.as_ref())
            .map(|(n, _)| n.clone())
            .unwrap_or_default();
    } else {
        draft.mode = FIXED;
        draft.percent = a["percent"].as_f64().unwrap_or(100.0) as f32;
    }
    draft
}

/// The curve a header would follow: a saved one, or the one it already runs.
fn header_curve(
    view: &Value,
    id: &str,
    draft: &Draft,
    curves: &[(String, FanCurve)],
) -> Option<FanCurve> {
    if draft.curve.is_empty() {
        let a = assignment(view, id).filter(|a| a["mode"] == "curve")?;
        return serde_json::from_value(a["curve"].clone()).ok();
    }
    curves
        .iter()
        .find(|(n, _)| *n == draft.curve)
        .map(|(_, c)| c.clone())
}

/// The daemon call for a header, `None` while something is missing. Pumps are
/// always requested at 100 %, whatever else is selected.
fn header_request(
    view: &Value,
    id: &str,
    draft: &Draft,
    curves: &[(String, FanCurve)],
) -> Option<(&'static str, Value)> {
    if draft.mode == FIRMWARE {
        return Some(("cooling.hwmon.release", json!({ "channel_id": id })));
    }
    match draft.role {
        Role::Unknown => None,
        Role::Pump => Some((
            "cooling.hwmon.set",
            json!({ "channel_id": id, "mode": "manual", "percent": 100.0, "pump": true }),
        )),
        Role::Fan if draft.mode == FIXED => Some((
            "cooling.hwmon.set",
            json!({ "channel_id": id, "mode": "manual",
                "percent": draft.percent.clamp(floor(view).min(100.0), 100.0), "pump": false }),
        )),
        Role::Fan => {
            let curve = header_curve(view, id, draft, curves)?;
            let known = temperatures(view).iter().any(|s| s.0 == draft.sensor);
            (known && curve.validate().is_ok()).then(|| {
                (
                    "cooling.hwmon.set",
                    json!({ "channel_id": id, "mode": "curve", "curve": curve,
                        "sensor_id": draft.sensor, "pump": false }),
                )
            })
        }
    }
}

/// What controls the header now, in a few words.
fn summary(view: &Value, id: &str, curves: &[(String, FanCurve)]) -> String {
    let now = current(view, id, curves);
    match now.mode {
        FIRMWARE => "BIOS".into(),
        _ if now.role == Role::Pump => format!("{} · 100 %", t("cooling.hwmonSection.pump")),
        FIXED => tf(
            "cooling.fanModel.valueFixed",
            &[("p0", &short(now.percent))],
        ),
        _ if now.curve.is_empty() => t("cooling.fanModel.customCurve"),
        _ => tf("cooling.fanModel.curveValue", &[("p0", &now.curve)]),
    }
}

/// Headers that still run `curve` in the version from before an edit.
pub fn followers(view: &Value, curve: &FanCurve) -> Vec<String> {
    items(&view["assignments"])
        .filter(|a| a["mode"] == "curve" && a["pump"] != true)
        .filter(|a| {
            serde_json::from_value::<FanCurve>(a["curve"].clone()).is_ok_and(|c| c == *curve)
        })
        .filter_map(|a| a["channel_id"].as_str().map(str::to_owned))
        .collect()
}

/// Sends the edited curve to these headers; sensor and role stay.
pub fn follow(ctx: &Ctx, ids: &[String], curve: &FanCurve) {
    let view = ctx.slice("hwmon");
    if locked(ctx) || curve.validate().is_err() {
        return;
    }
    for id in ids {
        // Only what is still a curve-driven fan by now.
        let Some(a) = assignment(&view, id).filter(|a| a["mode"] == "curve" && a["pump"] != true)
        else {
            continue;
        };
        ctx.act(
            "cooling.hwmon.set",
            json!({ "channel_id": id, "mode": "curve", "curve": curve,
                "sensor_id": a["sensor_id"], "pump": false }),
            "",
        );
    }
}

pub fn header_name(view: &Value, id: &str) -> String {
    items(&view["chips"])
        .flat_map(|c| items(&c["pwms"]))
        .find(|p| p["channel_id"] == id)
        .map_or(id, |p| text(p, "label"))
        .to_owned()
}

fn header_ids(view: &Value) -> Vec<String> {
    items(&view["chips"])
        .flat_map(|c| items(&c["pwms"]))
        .filter_map(|p| p["channel_id"].as_str().map(str::to_owned))
        .collect()
}

fn header_row(
    view: &Value,
    (chip, pwm): (&Value, &Value),
    draft: &Draft,
    curves: &[(String, FanCurve)],
    allowed: (bool, bool),
    old: Option<HeaderRow>,
) -> HeaderRow {
    let id = text(pwm, "channel_id");
    let mut detail = Vec::new();
    let rpm = items(&chip["fans"])
        .find(|f| !f["index"].is_null() && f["index"] == pwm["paired_fan"])
        .and_then(|f| f["rpm"].as_f64());
    if let Some(rpm) = rpm {
        detail.push(format!("{rpm:.0} RPM"));
    }
    if let Some(percent) = pwm["percent"].as_f64() {
        detail.push(format!("{percent:.0} %"));
    }
    let status = items(&view["status"]).find(|s| s["channel_id"] == id);
    let state = status.map_or("", |s| text(s, "state"));
    let writable = pwm["writable"] == true;
    let sensors = temperatures(view);
    let assigned = assignment(view, id);
    let keeps = assigned.is_some_and(|a| a["mode"] == "curve")
        && current(view, id, curves).curve.is_empty();
    let mut names: Vec<String> = curves.iter().map(|(n, _)| n.clone()).collect();
    if keeps {
        names.insert(0, t("cooling.fanCard.keepCurrentCurve"));
    }
    let curve = if draft.curve.is_empty() {
        if keeps {
            0
        } else {
            -1
        }
    } else {
        index_of(&names, &draft.curve)
    };
    let hint = if !writable {
        format!(
            "{} packaging/linux/60-freergb.rules {}",
            t("cooling.hwmonSection.readOnlyInstall"),
            t("cooling.hwmonSection.forWriteAccess")
        )
    } else if draft.mode == FIRMWARE {
        String::new()
    } else if draft.role == Role::Unknown {
        t("cooling.fans.needRole")
    } else if draft.role == Role::Pump {
        t("cooling.fanCard.pumpsStayAt100")
    } else if draft.mode == CURVE && names.is_empty() {
        t("cooling.fans.needCurve")
    } else if header_curve(view, id, draft, curves)
        .is_some_and(|c| draft.mode == CURVE && c.minimum_percent < floor(view))
    {
        tf(
            "cooling.fan.belowFloor",
            &[
                ("floor", &short(floor(view))),
                ("role", &t("cooling.role.fan")),
            ],
        )
    } else {
        String::new()
    };
    let message = status.map_or("", |s| text(s, "message"));
    let hint = [message, &hint]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let (connected, locked) = allowed;
    // Going back to the firmware needs no accepted notice.
    let useful = if draft.mode == FIRMWARE {
        assigned.is_some()
    } else {
        !locked && *draft != current(view, id, curves)
    };
    HeaderRow {
        id: id.into(),
        name: text(pwm, "label").into(),
        detail: detail.join(" · ").into(),
        summary: summary(view, id, curves).into(),
        state: if state.is_empty() {
            "".into()
        } else {
            state_label(state).into()
        },
        tone: match state {
            "running" => Tone::Success,
            "faulted" => Tone::Danger,
            "" => Tone::Neutral,
            _ => Tone::Warning,
        },
        writable,
        mode: draft.mode as i32,
        role: match draft.role {
            Role::Unknown => 0,
            Role::Fan => 1,
            Role::Pump => 2,
        },
        percent: draft.percent.max(floor(view)),
        floor: floor(view),
        sensor: sensors
            .iter()
            .position(|s| s.0 == draft.sensor)
            .map_or(-1, |i| i as i32),
        sensors: keep_list(
            old.as_ref().map(|o| o.sensors.clone()),
            sensors.into_iter().map(|s| s.1).collect(),
        ),
        curve,
        curves: keep_list(old.map(|o| o.curves), names),
        hint: hint.into(),
        can_apply: connected
            && writable
            && useful
            && header_request(view, id, draft, curves).is_some(),
    }
}

fn show_hwmon(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<Fans>();
    let view = ctx.slice("hwmon");
    let started = view["started"] == true;
    g.set_hwmon(started);
    if !started {
        return;
    }
    let curves = saved(&ctx.slice("curves"));
    g.set_hwmon_paused(view["paused"] == true);
    g.set_assigned(items(&view["assignments"]).next().is_some());
    let allowed = (connected(ctx), locked(ctx));
    let old = g.get_headers();
    let rows = items(&view["chips"])
        .flat_map(|chip| items(&chip["pwms"]).map(move |pwm| (chip, pwm)))
        .enumerate()
        .map(|(i, (chip, pwm))| {
            let id = text(pwm, "channel_id");
            let now = current(&view, id, &curves);
            let draft = state.headers.get(id).unwrap_or(&now);
            header_row(&view, (chip, pwm), draft, &curves, allowed, old.row_data(i))
        })
        .collect();
    set_model(&old, rows, |m| g.set_headers(m));
}

/// Changes the draft of the header in this row.
fn edit_header(ctx: &Ctx, shared: &Shared, row: i32, change: impl FnOnce(&mut Draft, &Value)) {
    let view = ctx.slice("hwmon");
    let mut s = shared.borrow_mut();
    if let Some(id) = header_ids(&view).get(row as usize) {
        let now = current(&view, id, &saved(&ctx.slice("curves")));
        let mut draft = s.headers.get(id).cloned().unwrap_or_else(|| now.clone());
        change(&mut draft, &view);
        // A pump has no speed or curve to choose.
        if draft.role == Role::Pump && draft.mode == CURVE {
            draft.mode = FIXED;
        }
        if draft == now {
            s.headers.remove(id);
        } else {
            s.headers.insert(id.clone(), draft);
        }
    }
    show_hwmon(ctx, &mut s);
}

/// Sends the header's choice. The first take-over of a header asks once.
pub fn apply_header(ctx: &Ctx, state: &mut State, shared: &Shared, id: String, confirmed: bool) {
    let view = ctx.slice("hwmon");
    let curves = saved(&ctx.slice("curves"));
    let Some(draft) = state.headers.get(&id).cloned() else {
        return;
    };
    let Some((method, params)) = header_request(&view, &id, &draft, &curves) else {
        return;
    };
    if draft.mode != FIRMWARE {
        if locked(ctx) {
            return;
        }
        // Also when a channel stops being treated as a pump.
        let known =
            assignment(&view, &id).is_some_and(|a| a["pump"] != true || draft.role == Role::Pump);
        if !confirmed && !known {
            let name = header_name(&view, &id);
            ask(
                ctx,
                state,
                Ask::Header(id),
                name,
                t("cooling.live.confirmStart"),
                t("cooling.liveSession.continue"),
            );
            return;
        }
    }
    let shared = shared.clone();
    ctx.call(method, params, move |ctx, reply| match reply {
        Ok(_) => {
            let mut s = shared.borrow_mut();
            // Follow the daemon again, unless the choice changed meanwhile.
            if s.headers.get(&id) == Some(&draft) {
                s.applied.insert(id.clone(), draft);
            }
        }
        Err(error) => ctx.fail(&error),
    });
}

/// Forgets drafts the daemon has taken over; called for a new hwmon state.
pub fn settle(state: &mut State) {
    for (id, draft) in std::mem::take(&mut state.applied) {
        if state.headers.get(&id) == Some(&draft) {
            state.headers.remove(&id);
        }
    }
}

/// Capability the protected inventory reports for a control.
fn tier(channel: &Value) -> &'static str {
    if channel["control_available"] != true {
        return "read_only";
    }
    match channel["support"]["tier"].as_str() {
        Some("verified") => "verified",
        Some("lhm_supported") => "lhm_supported",
        _ => "unknown",
    }
}

fn tier_label(tier: &str) -> String {
    t(match tier {
        "verified" => "cooling.support.verified",
        "lhm_supported" => "cooling.support.lhmSupported",
        "unrestricted" => "cooling.support.unrestricted",
        "read_only" => "cooling.support.readOnly",
        _ => "cooling.support.unknown",
    })
}

/// Why the daemon refuses this control, if it does.
fn refusal(channel: &Value) -> Option<&'static str> {
    if channel["support"]["software_mode"] == true {
        Some("cooling.support.anotherProgramAlreadyControlsThisHeaderSoftware")
    } else if channel["support"]["held_full"] == true {
        Some("cooling.support.heldAt100AfterAWorkerCrash")
    } else {
        None
    }
}

/// `(native id, label)` of the channels of one kind.
pub fn channels(list: &Value, kind: &str) -> Vec<(String, String)> {
    items(list)
        .filter(|c| c["kind"] == kind && c["provider"] != "mainboard.hwmon")
        .filter_map(|c| {
            let id = c["reading"]["id"].as_str()?;
            let name = text(c, "name");
            let label = if kind == "control" {
                format!("{name} · {} · {id}", tier_label(tier(c)))
            } else {
                format!("{name} · {id}")
            };
            Some((id.to_owned(), label))
        })
        .collect()
}

pub fn board_temperatures(list: &Value) -> Vec<(String, String)> {
    items(list)
        .filter(|s| s["provider"] == "mainboard.lhm" && s["sensor"]["unit"] == "°C")
        .filter_map(|s| {
            let id = s["sensor"]["id"].as_str()?;
            Some((
                id.to_owned(),
                format!("{} · {id}", text(&s["sensor"], "name")),
            ))
        })
        .collect()
}

/// Everything that decides whether a session may be requested.
struct Live<'a> {
    status: &'a Value,
    channels: &'a Value,
    sensors: &'a Value,
    support: &'a Value,
    bindings: &'a Value,
    background: &'a Value,
    curves: &'a [(String, FanCurve)],
    connected: bool,
    locked: bool,
}

const ACTIVE: [&str; 3] = ["authorizing", "executing", "stopping"];

fn jobs(status: &Value) -> Vec<&Value> {
    if status["jobs"].is_array() {
        items(&status["jobs"]).collect()
    } else if status["job_id"].is_null() {
        Vec::new()
    } else {
        vec![status]
    }
}

fn active(job: &Value) -> bool {
    ACTIVE.contains(&text(job, "state"))
}

impl Live<'_> {
    fn channel(&self, pick: &Selection) -> Option<&Value> {
        items(self.channels)
            .find(|c| c["kind"] == "control" && c["reading"]["id"] == pick.control.as_str())
    }
    fn bound_as_pump(&self, pick: &Selection) -> bool {
        let id = self.channel(pick).map(|c| &c["id"]);
        items(&self.bindings["config"]["bindings"])
            .any(|b| Some(&b["control_id"]) == id && b["role"] == "pump")
    }
    fn unlocked(&self, pick: &Selection) -> bool {
        self.support["unrestricted_enabled"] == true
            && self.support["channels"][pick.control.as_str()]["unlock"] == "unlocked"
    }
    fn floor(&self, pick: &Selection) -> f32 {
        if self.unlocked(pick) {
            0.0
        } else {
            40.0
        }
    }
    fn ready(&self, pick: &Selection) -> bool {
        let known = |list: Vec<(String, String)>, id: &str| list.iter().any(|x| x.0 == id);
        self.connected
            && !self.locked
            && pick.confirmed
            && self.status["available"] == true
            && self.status["state"] != "blocked"
            && !jobs(self.status)
                .iter()
                .any(|j| active(j) && j["control_id"] == pick.control.as_str())
            && self.channel(pick).is_some_and(|c| refusal(c).is_none())
            && !self.bound_as_pump(pick)
            // The background service already controls this output.
            && !items(&self.background["saved"]["channels"])
                .any(|c| c["control_id"] == pick.control.as_str())
            && known(channels(self.channels, "fan"), &pick.rpm)
            && known(board_temperatures(self.sensors), &pick.temperature)
    }
    fn curve(&self, pick: &Selection) -> Option<&FanCurve> {
        self.curves
            .iter()
            .find(|(n, _)| *n == pick.curve)
            .map(|(_, c)| c)
    }
    /// The selected curve, if live control may run it.
    fn live_curve(&self, pick: &Selection) -> Option<&FanCurve> {
        self.curve(pick).filter(|c| {
            c.validate().is_ok()
                && c.critical_c <= 100.0
                && (c.minimum_percent >= 40.0 || self.unlocked(pick))
        })
    }
    /// Parameters of `cooling.sessions.start`, `None` while a guard is open.
    fn start(&self, pick: &Selection, mode: &str, duty: f32) -> Option<Value> {
        if !self.ready(pick) {
            return None;
        }
        let mut params = json!({
            "mode": mode, "control_id": pick.control, "temperature_id": pick.temperature,
            "rpm_id": pick.rpm, "confirmed_fan": pick.confirmed,
        });
        match mode {
            "curve" => params["curve"] = json!(self.live_curve(pick)?),
            "manual" => params["duty_percent"] = json!(duty.clamp(self.floor(pick), 100.0).round()),
            "calibration" | "channel_test" => {
                let critical = self.curve(pick).map_or(80.0, |c| c.critical_c);
                if critical > 100.0 {
                    return None;
                }
                params["critical_c"] = json!(critical);
            }
            _ => return None,
        }
        Some(params)
    }
    /// The saved background channels plus this selection.
    fn background(&self, pick: &Selection, view: &Value) -> Option<Value> {
        let mut channels: Vec<Value> = items(&view["saved"]["channels"]).cloned().collect();
        let duplicate = channels
            .iter()
            .any(|c| c["control_id"] == pick.control.as_str());
        let busy = view["apply"]["state"] == "applying";
        if !self.ready(pick) || duplicate || busy || channels.len() >= 8 {
            return None;
        }
        channels.push(json!({
            "control_id": pick.control, "temperature_id": pick.temperature, "rpm_id": pick.rpm,
            "curve": self.live_curve(pick)?, "confirmed_fan": true,
        }));
        Some(json!({ "channels": channels }))
    }
}

/// Reads the slices a [`Live`] check needs and runs `f` with it.
fn with_live<R>(ctx: &Ctx, f: impl FnOnce(&Live) -> R) -> R {
    f(&Live {
        status: &ctx.slice("cooling_session"),
        channels: &ctx.slice("cooling_channels"),
        sensors: &ctx.slice("monitoring_sensors"),
        support: &ctx.slice("cooling_support"),
        bindings: &ctx.slice("cooling_bindings"),
        background: &ctx.slice("cooling_background"),
        curves: &saved(&ctx.slice("curves")),
        connected: connected(ctx),
        locked: locked(ctx),
    })
}

/// One line per channel with a running or failed job, newest job first.
fn job_rows(status: &Value, names: &[(String, String)]) -> Vec<JobRow> {
    let mut rows: Vec<JobRow> = Vec::new();
    let mut seen = Vec::new();
    let mut all = jobs(status);
    all.sort_by_key(|j| std::cmp::Reverse(j["job_id"].as_u64()));
    for job in all {
        let id = text(job, "control_id");
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let state = text(job, "state");
        let bad = matches!(state, "faulted" | "failed" | "blocked");
        if !active(job) && !bad {
            continue;
        }
        let mode = t(&format!("cooling.mode.{}", text(job, "mode")));
        rows.push(JobRow {
            control: id.into(),
            name: names
                .iter()
                .find(|n| n.0 == id)
                .map_or(id, |n| n.1.as_str())
                .into(),
            state: if state == "executing" {
                tf("cooling.liveModel.valueRunning", &[("p0", &mode)]).into()
            } else {
                state_label(state).into()
            },
            bad,
            error: text(job, "error").into(),
            can_stop: matches!(state, "authorizing" | "executing"),
        });
    }
    rows
}

fn show_live(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<Fans>();
    let duty = state.duty;
    with_live(ctx, |live| {
        g.set_live(live.status["available"] == true);
        let pick = &mut state.pick;
        let list = |rows: &[(String, String)]| -> Vec<SharedString> {
            rows.iter().map(|r| r.1.as_str().into()).collect()
        };
        let place = |rows: &[(String, String)], id: &str| {
            rows.iter().position(|r| r.0 == id).map_or(-1, |i| i as i32)
        };
        let controls = channels(live.channels, "control");
        let rpms = channels(live.channels, "fan");
        let temps = board_temperatures(live.sensors);
        g.set_control(place(&controls, &pick.control));
        g.set_rpm(place(&rpms, &pick.rpm));
        g.set_temperature(place(&temps, &pick.temperature));
        set_model(&g.get_controls(), list(&controls), |m| g.set_controls(m));
        set_model(&g.get_rpms(), list(&rpms), |m| g.set_rpms(m));
        set_model(&g.get_temperatures(), list(&temps), |m| {
            g.set_temperatures(m)
        });
        let names: Vec<SharedString> = live.curves.iter().map(|c| c.0.as_str().into()).collect();
        g.set_curve(
            live.curves
                .iter()
                .position(|c| c.0 == pick.curve)
                .map_or(-1, |i| i as i32),
        );
        set_model(&g.get_curves(), names, |m| g.set_curves(m));

        let channel = live.channel(pick);
        let evidence = &live.support["channels"][pick.control.as_str()];
        g.set_support(
            channel
                .map(|c| {
                    format!(
                        "{} · {} {}{}",
                        tf(
                            "cooling.supportBadge.supportValue",
                            &[("p0", &tier_label(tier(c)))]
                        ),
                        t("cooling.liveSession.channelTest"),
                        state_label(evidence["test"].as_str().unwrap_or("none")),
                        t("cooling.liveSession.theTestRuns1007050Never"),
                    )
                })
                .unwrap_or_default()
                .into(),
        );
        g.set_refusal(channel.and_then(refusal).map(t).unwrap_or_default().into());
        let mut hints = Vec::new();
        if channel.is_some_and(|c| tier(c) == "lhm_supported") {
            hints.push(t(
                "cooling.liveSession.lhmSupportedChannelsRunReducedSpeedCurves",
            ));
        }
        if live.bound_as_pump(pick) {
            hints.push(t("cooling.liveSession.thisHeaderIsAssignedAsAPump"));
        }
        if live.curves.is_empty() {
            hints.push(t("cooling.fans.needCurve"));
        }
        hints.push(t("cooling.liveSession.liveCurvesRequireAMinimumOf40"));
        set_model(
            &g.get_hints(),
            hints.into_iter().map(SharedString::from).collect(),
            |m| g.set_hints(m),
        );
        g.set_confirmed(pick.confirmed);
        g.set_duty_floor(live.floor(pick));
        g.set_duty(duty.clamp(live.floor(pick), 100.0));
        g.set_can_curve(live.start(pick, "curve", duty).is_some());
        g.set_can_measure(live.start(pick, "channel_test", duty).is_some());
        g.set_can_fixed(live.start(pick, "manual", duty).is_some());

        let names: Vec<_> = items(live.channels)
            .filter_map(|c| {
                Some((
                    c["reading"]["id"].as_str()?.to_owned(),
                    text(c, "name").to_owned(),
                ))
            })
            .collect();
        let rows = job_rows(live.status, &names);
        let running = jobs(live.status).iter().filter(|j| active(j)).count();
        g.set_any_active(running > 0);
        g.set_job_count(
            tf(
                "cooling.live.count",
                &[("active", &running.to_string()), ("max", "16")],
            )
            .into(),
        );
        set_model(&g.get_jobs(), rows, |m| g.set_jobs(m));
        g.set_error(text(live.status, "error").into());
        let report = &live.status["report"];
        g.set_report(
            if report.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(report).unwrap_or_default()
            }
            .into(),
        );
        show_background(ctx, &g, live, &names, &state.pick, &mut state.profile);
    });
    g.set_profile_name(state.profile_name.clone().into());
}

fn show_background(
    ctx: &Ctx,
    g: &Fans,
    live: &Live,
    names: &[(String, String)],
    pick: &Selection,
    profile: &mut String,
) {
    let view = ctx.slice("cooling_background");
    let shown = view["available"] == true && live.status["available"] == true;
    g.set_background(shown);
    if !shown {
        return;
    }
    let rows = items(&view["service"]["channels"])
        .map(|c| {
            let id = text(c, "control_id");
            let mut state = state_label(text(c, "state"));
            if let Some(duty) = c["duty_percent"].as_f64() {
                state += &format!(" · {duty:.0} %");
            }
            if let Some(tier) = c["tier"].as_str() {
                state += &format!(" · {}", tier_label(tier));
            }
            JobRow {
                control: id.into(),
                name: names
                    .iter()
                    .find(|n| n.0 == id)
                    .map_or(id, |n| n.1.as_str())
                    .into(),
                state: state.into(),
                bad: !text(c, "fault").is_empty(),
                error: text(c, "fault").into(),
                can_stop: false,
            }
        })
        .collect();
    set_model(&g.get_background_rows(), rows, |m| g.set_background_rows(m));
    let applying = view["apply"]["state"] == "applying";
    g.set_can_background(live.background(pick, &view).is_some());
    g.set_can_disable_background(
        live.connected && !applying && items(&view["saved"]["channels"]).next().is_some(),
    );
    let profiles = ctx.slice("cooling_profiles");
    let list: Vec<String> = items(&profiles["profiles"])
        .map(|p| text(p, "name").to_owned())
        .collect();
    if !list.contains(profile) {
        profile.clear();
    }
    g.set_profile(index_of(&list, profile));
    set_model(
        &g.get_profiles(),
        list.into_iter().map(SharedString::from).collect(),
        |m| g.set_profiles(m),
    );
    g.set_active_profile(text(&profiles, "active").into());
    g.set_can_profile(live.connected && !live.locked && !applying);
    let errors = [text(&profiles, "error"), text(&view["apply"], "error")];
    g.set_background_error(
        errors
            .into_iter()
            .filter(|e| !e.is_empty())
            .map(explain)
            .collect::<Vec<_>>()
            .join("\n")
            .into(),
    );
}

pub fn show(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    ui.global::<Fans>().set_connected(connected(ctx));
    show_hwmon(ctx, state);
    show_live(ctx, state);
}

/// A new selection needs a new "not a pump" confirmation.
pub fn pick_control(state: &mut State, id: String) {
    if state.pick.control != id {
        state.pick.control = id;
        state.pick.confirmed = false;
        state.confirmation.clear();
        state.understood = false;
    }
}

/// Runs a confirmed start. Every guard is checked again, because the state
/// may have changed while the question was open.
pub fn start(ctx: &Ctx, state: &State, mode: &str) {
    if let Some(params) = with_live(ctx, |l| l.start(&state.pick, mode, state.duty)) {
        ctx.act("cooling.sessions.start", params, "");
    }
}

pub fn run_background(ctx: &Ctx, state: &State) {
    let view = ctx.slice("cooling_background");
    if let Some(params) = with_live(ctx, |l| l.background(&state.pick, &view)) {
        ctx.act("cooling.background.apply", params, "");
    }
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Fans>();
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_mode(move |row, mode| {
        edit_header(&c, &s, row, |d, _| d.mode = (mode as usize).min(CURVE))
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_role(move |row, role| {
        edit_header(&c, &s, row, |d, _| {
            d.role = match role {
                1 => Role::Fan,
                2 => Role::Pump,
                _ => Role::Unknown,
            }
        })
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_percent(move |row, v| {
        edit_header(&c, &s, row, |d, view| {
            d.percent = v.clamp(floor(view), 100.0)
        })
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_sensor(move |row, i| {
        edit_header(&c, &s, row, |d, view| {
            if let Some(sensor) = temperatures(view).get(i as usize) {
                d.sensor = sensor.0.clone();
            }
        })
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_curve(move |row, i| {
        let curves = saved(&c.slice("curves"));
        let view = c.slice("hwmon");
        let ids = header_ids(&view);
        // Entry 0 keeps a running curve that is not among the saved ones.
        let keeps = ids.get(row as usize).is_some_and(|id| {
            assignment(&view, id).is_some_and(|a| a["mode"] == "curve")
                && current(&view, id, &curves).curve.is_empty()
        });
        let name = (i - i32::from(keeps))
            .try_into()
            .ok()
            .and_then(|i: usize| curves.get(i))
            .map(|c| c.0.clone())
            .unwrap_or_default();
        edit_header(&c, &s, row, |d, _| d.curve = name);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_header_apply(move |row| {
        let id = header_ids(&c.slice("hwmon")).get(row as usize).cloned();
        if let Some(id) = id {
            apply_header(&c, &mut s.borrow_mut(), &s, id, false);
        }
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_release_all(move || {
        s.borrow_mut().headers.clear();
        c.act("cooling.hwmon.release", json!({}), "");
        show_hwmon(&c, &mut s.borrow_mut());
    });

    let (c, s) = (ctx.clone(), shared.clone());
    g.on_pick(move |what, index| {
        let mut s = s.borrow_mut();
        let id = |rows: Vec<(String, String)>| {
            rows.into_iter()
                .nth(index.max(0) as usize)
                .map(|r| r.0)
                .unwrap_or_default()
        };
        match what.as_str() {
            "control" => {
                let next = id(channels(&c.slice("cooling_channels"), "control"));
                pick_control(&mut s, next);
            }
            "rpm" => {
                s.pick.rpm = id(channels(&c.slice("cooling_channels"), "fan"));
                s.pick.confirmed = false;
            }
            "temperature" => {
                s.pick.temperature = id(board_temperatures(&c.slice("monitoring_sensors")));
                s.pick.confirmed = false;
            }
            _ => {
                s.pick.curve = saved(&c.slice("curves"))
                    .get(index.max(0) as usize)
                    .map(|x| x.0.clone())
                    .unwrap_or_default();
            }
        }
        super::refresh(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_confirmed(move |on| {
        let mut s = s.borrow_mut();
        s.pick.confirmed = on;
        show_live(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_duty(move |v| {
        let mut s = s.borrow_mut();
        s.duty = v;
        show_live(&c, &mut s);
    });
    let question = |ctx: &Ctx, state: &mut State, what: Ask| {
        // Names what is about to be controlled.
        let name = match &what {
            Ask::Activate(profile) => Some(profile.clone()),
            _ => channels(&ctx.slice("cooling_channels"), "control")
                .into_iter()
                .find(|c| c.0 == state.pick.control)
                .map(|c| c.1),
        };
        ask(
            ctx,
            state,
            what,
            name.unwrap_or_else(|| t("cooling.liveSession.liveMotherboardFanControl")),
            t("cooling.live.confirmStart"),
            t("cooling.liveSession.continue"),
        );
    };
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_start(move |mode| question(&c, &mut s.borrow_mut(), Ask::Start(mode.into())));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_run_background(move || question(&c, &mut s.borrow_mut(), Ask::Background));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_activate_profile(move || {
        let mut s = s.borrow_mut();
        let profile = s.profile.clone();
        question(&c, &mut s, Ask::Activate(profile));
    });
    // Stopping never asks.
    let c = ctx.clone();
    g.on_stop(move |id| {
        c.act(
            "cooling.sessions.stop_channel",
            json!({ "control_id": id.as_str() }),
            "",
        )
    });
    let c = ctx.clone();
    g.on_stop_all(move || c.act("cooling.sessions.stop_all", Value::Null, ""));
    let c = ctx.clone();
    g.on_disable_background(move || {
        c.act("cooling.background.apply", json!({ "channels": [] }), "")
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_pick_profile(move |i| {
        let mut s = s.borrow_mut();
        s.profile = items(&c.slice("cooling_profiles")["profiles"])
            .nth(i.max(0) as usize)
            .map(|p| text(p, "name").to_owned())
            .unwrap_or_default();
        show_live(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_name_profile(move |name| {
        let mut s = s.borrow_mut();
        s.profile_name = name.into();
        show_live(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_save_profile(move || {
        let mut s = s.borrow_mut();
        let name = std::mem::take(&mut s.profile_name).trim().to_owned();
        if !name.is_empty() {
            c.act("cooling.profiles.save", json!({ "name": name }), "");
        }
        show_live(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_delete_profile(move || {
        let mut s = s.borrow_mut();
        let name = s.profile.clone();
        let title = tf("cooling.curvesSection.deleteValue", &[("p0", &name)]);
        ask(
            &c,
            &mut s,
            Ask::DeleteProfile(name),
            t("common.deleteConfirm"),
            title.clone(),
            title,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> Value {
        json!({"started": true, "floor_percent": 40.0, "unrestricted": true, "chips": [{
            "id": "c", "name": "nct", "temps": [{"index": 1, "label": "CPU", "celsius": 41.0}],
            "fans": [{"index": 1, "rpm": 900}],
            "pwms": [{"channel_id": "c/pwm1", "label": "CPU_FAN", "percent": 50, "writable": true, "paired_fan": 1}]}],
            "assignments": [], "status": []})
    }
    fn draft(mode: usize, role: Role) -> Draft {
        Draft {
            mode,
            percent: 10.0,
            sensor: "c/temp1".into(),
            curve: "Quiet".into(),
            role,
        }
    }
    fn curves() -> Vec<(String, FanCurve)> {
        vec![("Quiet".into(), FanCurve::default())]
    }

    #[test]
    fn pumps_run_at_full_speed_and_unknown_headers_are_left_alone() {
        for mode in [FIXED, CURVE] {
            let request = header_request(&view(), "c/pwm1", &draft(mode, Role::Unknown), &curves());
            assert_eq!(request, None);
            // Also with unrestricted control switched on.
            let (method, params) =
                header_request(&view(), "c/pwm1", &draft(mode, Role::Pump), &curves()).unwrap();
            assert_eq!(method, "cooling.hwmon.set");
            assert_eq!(params["percent"], 100.0);
            assert_eq!(
                (&params["mode"], &params["pump"]),
                (&json!("manual"), &json!(true))
            );
        }
    }

    #[test]
    fn fans_keep_the_floor_and_need_a_curve_and_a_sensor() {
        let fan = |mode| draft(mode, Role::Fan);
        let params = header_request(&view(), "c/pwm1", &fan(FIXED), &curves())
            .unwrap()
            .1;
        assert_eq!(params["percent"], 40.0);
        let params = header_request(&view(), "c/pwm1", &fan(CURVE), &curves())
            .unwrap()
            .1;
        assert_eq!(params["sensor_id"], "c/temp1");
        assert!(header_request(&view(), "c/pwm1", &fan(CURVE), &[]).is_none());
        let gone = Draft {
            sensor: "c/temp9".into(),
            ..fan(CURVE)
        };
        assert!(header_request(&view(), "c/pwm1", &gone, &curves()).is_none());
        let release = header_request(&view(), "c/pwm1", &fan(FIRMWARE), &[]).unwrap();
        assert_eq!(release.0, "cooling.hwmon.release");
    }

    #[test]
    fn an_unsaved_running_curve_can_be_kept() {
        let mut view = view();
        let running = FanCurve {
            critical_c: 90.0,
            ..FanCurve::default()
        };
        view["assignments"] = json!([{"channel_id": "c/pwm1", "mode": "curve", "curve": running, "sensor_id": "c/temp1", "pump": false}]);
        let now = current(&view, "c/pwm1", &curves());
        assert_eq!(
            (now.mode, now.curve.as_str(), now.role),
            (CURVE, "", Role::Fan)
        );
        let params = header_request(&view, "c/pwm1", &now, &curves()).unwrap().1;
        assert_eq!(params["curve"]["critical_c"], 90.0);
    }

    #[test]
    fn a_locked_or_unchanged_header_cannot_be_applied() {
        let view = view();
        let (chip, pwm) = (&view["chips"][0], &view["chips"][0]["pwms"][0]);
        let row = |draft: &Draft, locked| {
            header_row(&view, (chip, pwm), draft, &curves(), (true, locked), None)
        };
        let fan = draft(FIXED, Role::Fan);
        assert!(row(&fan, false).can_apply);
        assert!(!row(&fan, true).can_apply);
        assert!(!row(&current(&view, "c/pwm1", &[]), false).can_apply);
        assert_eq!(row(&fan, false).detail, "900 RPM · 50 %");
    }

    struct Fixture {
        status: Value,
        channels: Value,
        sensors: Value,
        support: Value,
        bindings: Value,
        background: Value,
        curves: Vec<(String, FanCurve)>,
    }
    impl Fixture {
        fn new() -> Self {
            Self {
                status: json!({"available": true, "state": "idle"}),
                channels: json!([
                    {"id": "x", "kind": "control", "name": "CPU", "control_available": true, "reading": {"id": "c"}, "support": {"tier": "verified"}},
                    {"id": "y", "kind": "fan", "name": "CPU", "reading": {"id": "f"}}]),
                sensors: json!([{"provider": "mainboard.lhm", "sensor": {"id": "t", "name": "CPU", "unit": "°C"}}]),
                support: json!({"unrestricted_enabled": false, "channels": {}}),
                bindings: Value::Null,
                background: Value::Null,
                curves: vec![(
                    "Quiet".into(),
                    FanCurve {
                        minimum_percent: 30.0,
                        ..FanCurve::default()
                    },
                )],
            }
        }
        fn start(&self, pick: &Selection, mode: &str, locked: bool) -> Option<Value> {
            self.live(locked).start(pick, mode, 10.0)
        }
        fn live(&self, locked: bool) -> Live<'_> {
            Live {
                status: &self.status,
                channels: &self.channels,
                sensors: &self.sensors,
                support: &self.support,
                bindings: &self.bindings,
                background: &self.background,
                curves: &self.curves,
                connected: true,
                locked,
            }
        }
    }
    fn pick(confirmed: bool) -> Selection {
        Selection {
            control: "c".into(),
            rpm: "f".into(),
            temperature: "t".into(),
            curve: "Quiet".into(),
            confirmed,
        }
    }

    #[test]
    fn a_session_needs_every_guard() {
        let mut f = Fixture::new();
        let manual = f.start(&pick(true), "manual", false).unwrap();
        assert_eq!(manual["duty_percent"], 40.0, "never below the floor");
        assert_eq!(manual["confirmed_fan"], true);
        assert!(f.start(&pick(false), "manual", false).is_none());
        assert!(f.start(&pick(true), "manual", true).is_none());
        assert!(f.start(&pick(true), "anything", false).is_none());
        // Below 40 % only on a channel that was unlocked.
        assert!(f.start(&pick(true), "curve", false).is_none());
        f.support =
            json!({"unrestricted_enabled": true, "channels": {"c": {"unlock": "unlocked"}}});
        assert!(f.start(&pick(true), "curve", false).is_some());
        // A header marked as a pump is never started from here.
        f.bindings = json!({"config": {"bindings": [{"control_id": "x", "role": "pump"}]}});
        assert!(f.start(&pick(true), "curve", false).is_none());
        f.bindings = Value::Null;
        f.channels[0]["support"]["software_mode"] = json!(true);
        assert!(f.start(&pick(true), "manual", false).is_none());
        f.channels[0]["support"]["software_mode"] = json!(false);
        f.status = json!({"available": true, "state": "executing", "job_id": 1, "control_id": "c"});
        assert!(
            f.start(&pick(true), "manual", false).is_none(),
            "already running"
        );
        let mut f = Fixture::new();
        f.background = json!({"saved": {"channels": [{"control_id": "c"}]}});
        assert!(
            f.start(&pick(true), "manual", false).is_none(),
            "in background"
        );
    }

    #[test]
    fn background_adds_one_channel_once() {
        let mut f = Fixture::new();
        f.curves[0].1.minimum_percent = 40.0;
        for p in &mut f.curves[0].1.points {
            p.duty_percent = p.duty_percent.max(40.0);
        }
        let live = f.live(false);
        let empty = json!({"saved": {"channels": []}, "apply": {"state": "idle"}});
        let next = live.background(&pick(true), &empty).unwrap();
        assert_eq!(next["channels"].as_array().unwrap().len(), 1);
        let same = json!({"saved": next, "apply": {"state": "idle"}});
        assert!(live.background(&pick(true), &same).is_none());
        let busy = json!({"saved": {"channels": []}, "apply": {"state": "applying"}});
        assert!(live.background(&pick(true), &busy).is_none());
    }

    #[test]
    fn job_rows_show_the_newest_job_of_a_channel() {
        let status = json!({"jobs": [
            {"job_id": 1, "control_id": "c", "state": "faulted", "mode": "curve", "error": "old"},
            {"job_id": 2, "control_id": "c", "state": "executing", "mode": "manual"},
            {"job_id": 3, "control_id": "d", "state": "stopped"}]});
        let rows = job_rows(&status, &[("c".into(), "CPU".into())]);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].can_stop && !rows[0].bad);
        assert_eq!(rows[0].name, "CPU");
    }

    #[test]
    fn only_fans_running_the_old_curve_are_offered_the_new_one() {
        let (old, mut other) = (FanCurve::default(), FanCurve::default());
        other.critical_c = 80.0;
        let row = |id: &str, mode: &str, curve: &FanCurve, pump: bool| json!({ "channel_id": id, "mode": mode, "curve": curve, "pump": pump });
        let view = json!({ "assignments": [
            row("a", "curve", &old, false), row("b", "curve", &other, false),
            row("c", "manual", &old, false), row("d", "curve", &old, true)] });
        assert_eq!(followers(&view, &old), ["a"]);
    }
}
