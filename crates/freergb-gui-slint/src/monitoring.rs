//! Monitoring page: a card with history per sensor, local warning rules and
//! the diagnostic report. Samples and warnings run on every page.

mod alerts;
mod history;

use crate::cooling::sensor_names;
use crate::ctx::{error_text, on_ui, Ctx};
use crate::i18n::{t, tf};
use crate::models::set_model;
use crate::prefs::config_root;
use crate::sensors::{self, Sensor};
use crate::ui::{Monitoring, RuleRow, SensorCard, Shell, StatRow, Tone};
use alerts::{Alerts, Condition};
use history::Histories;
use serde_json::{json, Value};
use slint::{ComponentHandle, SharedString};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Without news from the poller for this long, readings are not live.
const SILENCE: Duration = Duration::from_secs(5);
const COOLING_PAGE: i32 = 3;
const PAGE: i32 = 4;

struct State {
    started: Instant,
    last_news: Option<Instant>,
    history: Histories,
    alerts: Alerts,
    warned: usize,
    dirty: bool,
    error: Option<String>,
    revision: i32,
    timer: slint::Timer,
}
type Shared = Rc<RefCell<State>>;

fn live(ctx: &Ctx, state: &State) -> bool {
    ctx.slice("connection")["connected"] == true
        && state.last_news.is_some_and(|at| at.elapsed() <= SILENCE)
}

fn collect(ctx: &Ctx) -> Vec<Sensor> {
    // Provider readings are only polled for the cooling and monitoring pages;
    // elsewhere the last answer would look live forever.
    let providers = if matches!(ctx.page(), COOLING_PAGE | PAGE) {
        ctx.slice("monitoring_sensors")
    } else {
        Value::Null
    };
    let mut all = sensors::collect(&ctx.slice("devices"), &providers);
    if !providers.is_null() {
        let names = sensor_names(
            &ctx.slice("cooling_channels"),
            &ctx.slice("cooling_bindings"),
        );
        for (device, id, name) in names {
            let mut own = all.iter_mut();
            if let Some(sensor) = own.find(|s| s.device_id == device && s.id == id) {
                sensor.name = name;
            }
        }
    }
    all
}

/// Custom temperature sources as `(name, value, error)`.
fn custom(values: &Value) -> Vec<(String, Option<f64>, String)> {
    values["values"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, r)| {
            (
                name.clone(),
                r["value"].as_f64(),
                r["error"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn custom_key(name: &str) -> String {
    format!("custom\n{name}")
}

fn card(sensor: &Sensor, live: bool, state: &State) -> SensorCard {
    let fresh = sensor.fresh_value().filter(|_| live);
    let rule = state
        .alerts
        .rules
        .iter()
        .find(|r| r.device == sensor.device_id && r.sensor == sensor.id);
    let warning = rule
        .and_then(|r| state.alerts.state(r))
        .and_then(|s| s.active)
        .filter(|c| matches!(c, Condition::Low | Condition::High));
    let (badge, tone) = match (fresh, warning) {
        (Some(_), Some(condition)) => (condition.label(), Tone::Danger),
        (Some(_), None) => (String::new(), Tone::Neutral),
        (None, _) if sensor.value.is_some() => (t("monitoring.stale"), Tone::Warning),
        (None, _) => (t("monitoring.unavailable"), Tone::Warning),
    };
    let key = sensor.key();
    SensorCard {
        device: sensor.device.as_str().into(),
        name: sensor.name.as_str().into(),
        value: sensor
            .value
            .map_or_else(|| "–".to_owned(), |v| sensors::number(v, &sensor.unit))
            .into(),
        unit: sensors::unit(&sensor.unit).into(),
        low: range(&state.history, &key, &sensor.unit).0.into(),
        high: range(&state.history, &key, &sensor.unit).1.into(),
        key: key.into(),
        badge: badge.into(),
        tone,
        live: fresh.is_some(),
        rule: match (rule, sensor.from_device) {
            (Some(_), _) => 2,
            (None, true) if state.alerts.rules.len() < alerts::MAX_RULES => 1,
            _ => 0,
        },
    }
}

/// Lowest and highest recorded reading; empty before the first one.
fn range(history: &Histories, key: &str, unit: &str) -> (String, String) {
    history
        .range(key)
        .map_or_else(Default::default, |(low, high)| {
            (sensors::number(low, unit), sensors::number(high, unit))
        })
}

fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h} h {m} min")
    } else if m > 0 {
        format!("{m} min {s} s")
    } else {
        format!("{s} s")
    }
}

fn stats(diagnostics: &Value, connection: &Value) -> Vec<StatRow> {
    if !diagnostics.is_object() {
        return Vec::new();
    }
    let row = |label: &str, value: String, detail: String| StatRow {
        label: t(label).into(),
        value: value.into(),
        detail: detail.into(),
    };
    let api = connection["api_version"]
        .as_u64()
        .map_or("–".to_owned(), |v| v.to_string());
    vec![
        row(
            "monitoring.fps",
            format!("{:.1}", diagnostics["measured_fps"].as_f64().unwrap_or(0.0)),
            diagnostics["target_fps"]
                .as_f64()
                .map_or(String::new(), |v| format!("/ {v:.0} fps")),
        ),
        row(
            "monitoring.uptime",
            duration(diagnostics["uptime_s"].as_f64().unwrap_or(0.0) as u64),
            String::new(),
        ),
        row(
            "monitoring.devices",
            diagnostics["devices"].as_u64().unwrap_or(0).to_string(),
            String::new(),
        ),
        row(
            "monitoring.version",
            connection["daemon_version"]
                .as_str()
                .unwrap_or("–")
                .to_owned(),
            format!("API {api}"),
        ),
    ]
}

/// Up to three decimals, without trailing zeros.
fn plain(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn rule_rows(alerts: &Alerts, all: &[Sensor]) -> Vec<RuleRow> {
    alerts
        .rules
        .iter()
        .map(|rule| {
            // A sensor that is gone is shown with its ids.
            let sensor = all
                .iter()
                .find(|s| s.device_id == rule.device && s.id == rule.sensor);
            let state = alerts.state(rule);
            let active = state.and_then(|s| s.active);
            let acknowledged = state.is_some_and(|s| s.acknowledged);
            let mut condition =
                active.map_or_else(|| t("monitoring.alerts.waiting"), Condition::label);
            if acknowledged && active != Some(Condition::Healthy) {
                condition += &format!(" · {}", t("monitoring.alerts.acknowledged"));
            }
            RuleRow {
                device: sensor.map_or(rule.device.as_str(), |s| &s.device).into(),
                sensor: sensor.map_or(rule.sensor.as_str(), |s| &s.name).into(),
                unit: sensors::unit(&rule.unit).into(),
                minimum: plain(rule.minimum).into(),
                maximum: plain(rule.maximum).into(),
                hysteresis: plain(rule.hysteresis).into(),
                condition: condition.into(),
                tone: match active {
                    None => Tone::Neutral,
                    Some(Condition::Healthy) => Tone::Success,
                    Some(_) if acknowledged => Tone::Warning,
                    Some(_) => Tone::Danger,
                },
                can_acknowledge: state.is_some_and(alerts::State::warns),
            }
        })
        .collect()
}

fn show(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<Monitoring>();
    let live = live(ctx, state);
    let all = collect(ctx);
    g.set_connected(ctx.slice("connection")["connected"] == true);
    let cards = all.iter().map(|s| card(s, live, state)).collect();
    set_model(&g.get_sensors(), cards, |m| g.set_sensors(m));
    let cards = custom(&ctx.slice("sensor_values"))
        .into_iter()
        .map(|(name, value, error)| {
            let key = custom_key(&name);
            let ok = live && value.is_some();
            SensorCard {
                low: range(&state.history, &key, "°C").0.into(),
                high: range(&state.history, &key, "°C").1.into(),
                key: key.into(),
                name: name.into(),
                device: error.into(),
                value: value.map_or("–".to_owned(), |v| format!("{v:.1}")).into(),
                unit: "°C".into(),
                badge: if ok {
                    "".into()
                } else {
                    t("monitoring.unavailable").into()
                },
                tone: Tone::Warning,
                live: ok,
                rule: 0,
            }
        })
        .collect();
    set_model(&g.get_custom(), cards, |m| g.set_custom(m));
    state.revision = state.revision.wrapping_add(1);
    g.set_revision(state.revision);

    set_model(&g.get_rules(), rule_rows(&state.alerts, &all), |m| {
        g.set_rules(m)
    });
    g.set_open_warnings(state.alerts.unacknowledged() as i32);
    g.set_rules_dirty(state.dirty);
    let error = alerts::validate(&state.alerts.rules)
        .err()
        .or_else(|| state.error.clone());
    g.set_rules_error(error.unwrap_or_default().into());

    let diagnostics = ctx.slice("diagnostics");
    let rows = stats(&diagnostics, &ctx.slice("connection"));
    set_model(&g.get_stats(), rows, |m| g.set_stats(m));
    let inputs = [
        ("audio", "monitoring.audio"),
        ("screen", "monitoring.screen"),
    ]
    .into_iter()
    .filter_map(|(field, key)| Some(tf(key, &[("value", diagnostics[field].as_str()?)]).into()))
    .collect::<Vec<SharedString>>();
    set_model(&g.get_inputs(), inputs, |m| g.set_inputs(m));
    // The text is only needed (and only costs time) on its tab.
    let raw = if g.get_tab() == 2 && diagnostics.is_object() {
        serde_json::to_string_pretty(&diagnostics).unwrap_or_default()
    } else {
        String::new()
    };
    g.set_raw(raw.into());
}

/// Once per second, on every page: samples, warnings and the badge.
fn tick(ctx: &Ctx, state: &mut State) {
    let now = state.started.elapsed().as_secs_f64();
    let live = live(ctx, state);
    let all = collect(ctx);
    let values = if ctx.page() == COOLING_PAGE || ctx.page() == PAGE {
        custom(&ctx.slice("sensor_values"))
    } else {
        Vec::new()
    };
    state.history.observe(
        all.iter().map(|s| history::reading(s, live)).chain(
            values
                .into_iter()
                .map(|(n, v, _)| (custom_key(&n), v.filter(|_| live))),
        ),
        now,
    );
    state.alerts.observe(&all, live, now);
    let open = state.alerts.unacknowledged();
    if open > state.warned {
        ctx.toast_error(&t("monitoring.alerts.active"));
    }
    state.warned = open;
    let ui = ctx.ui();
    ui.global::<Shell>().set_sensor_warnings(open as i32);
    if ctx.page() == PAGE {
        show(ctx, state);
    }
}

/// Saves only below the user's configuration folder and never overwrites.
fn save_report(report: &Value) -> Result<PathBuf, String> {
    let root = config_root()
        .ok_or("user configuration directory unavailable")?
        .join("diagnostics");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = root.join(format!("report-{time}-{}.json", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, report).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(path)
}

fn show_report(ctx: &Ctx, result: Result<PathBuf, String>) {
    let ui = ctx.ui();
    let g = ui.global::<Monitoring>();
    let (path, error) = match result {
        Ok(path) => (path.display().to_string(), String::new()),
        Err(error) => (String::new(), error),
    };
    g.set_saving(false);
    g.set_report_path(path.into());
    g.set_report_error(error.into());
}

pub fn init(ctx: &Ctx) {
    let (rules, error) = match alerts::read() {
        Ok(rules) => (rules, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let shared: Shared = Rc::new(RefCell::new(State {
        started: Instant::now(),
        last_news: None,
        history: Histories::default(),
        alerts: Alerts::new(rules),
        warned: 0,
        dirty: false,
        error,
        revision: 0,
        timer: slint::Timer::default(),
    }));
    let ui = ctx.ui();
    let g = ui.global::<Monitoring>();
    let s = shared.clone();
    g.on_graph(move |key, w, h, fill, _| s.borrow().history.path(&key, w, h, fill).into());

    let (c, s) = (ctx.clone(), shared.clone());
    g.on_add_rule(move |key| {
        let mut s = s.borrow_mut();
        if let Some(sensor) = collect(&c).iter().find(|x| x.key() == key.as_str()) {
            s.dirty |= s.alerts.add(sensor);
        }
        show(&c, &mut s);
        c.ui().global::<Monitoring>().set_tab(1);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_edit_rule(move |index, field, text| {
        let mut s = s.borrow_mut();
        let number = text
            .trim()
            .replace(',', ".")
            .replace('−', "-")
            .parse::<f64>();
        if let Some(v) = number.ok().filter(|v| v.is_finite()) {
            s.alerts.edit(index as usize, |r| match field.as_str() {
                "minimum" => r.minimum = v,
                "maximum" => r.maximum = v,
                _ => r.hysteresis = v,
            });
            s.dirty = true;
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_remove_rule(move |index| {
        let mut s = s.borrow_mut();
        s.alerts.remove(index as usize);
        s.dirty = true;
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_acknowledge(move |index| {
        let mut s = s.borrow_mut();
        s.alerts.acknowledge(index as usize);
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_save_rules(move || {
        let mut s = s.borrow_mut();
        s.error = alerts::write(&s.alerts.rules).err();
        if s.error.is_none() {
            s.dirty = false;
            c.toast(&t("monitoring.alerts.saved"));
        }
        show(&c, &mut s);
    });
    let c = ctx.clone();
    g.on_save_report(move |cooling| {
        c.ui().global::<Monitoring>().set_saving(true);
        let params = if cooling {
            json!({ "include_cooling_hardware": true })
        } else {
            Value::Null
        };
        c.call("diagnostics.export", params, |ctx, reply| match reply {
            Ok(report) => {
                std::thread::spawn(move || {
                    let result = save_report(&report);
                    on_ui(move |ctx| show_report(ctx, result));
                });
            }
            Err(error) => show_report(ctx, Err(error_text(&error))),
        });
    });

    let (c, s) = (ctx.clone(), shared.clone());
    shared.borrow().timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || tick(&c, &mut s.borrow_mut()),
    );
    ctx.on_slice(move |_, _, _| shared.borrow_mut().last_news = Some(Instant::now()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_times_are_short() {
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(3725), "1 h 2 min");
        assert_eq!(plain(10000.0), "10000");
        assert_eq!(plain(0.25), "0.25");
        assert!(stats(&Value::Null, &Value::Null).is_empty());
    }

    #[test]
    fn custom_sources_keep_their_error() {
        let all = custom(&json!({"values": {
            "a": {"value": 40.5, "error": null}, "b": {"value": null, "error": "stale"}}}));
        assert_eq!(all[0], ("a".into(), Some(40.5), String::new()));
        assert_eq!(all[1], ("b".into(), None, "stale".into()));
    }

    #[test]
    fn rules_of_lost_sensors_stay_visible() {
        let alerts = Alerts::new(vec![alerts::Rule {
            device: "gone".into(),
            sensor: "s".into(),
            unit: "RPM".into(),
            minimum: 1.0,
            maximum: 2.0,
            hysteresis: 0.0,
        }]);
        let rows = rule_rows(&alerts, &[]);
        assert_eq!(
            (rows[0].device.as_str(), rows[0].sensor.as_str()),
            ("gone", "s")
        );
        assert!(!rows[0].can_acknowledge);
    }
}
