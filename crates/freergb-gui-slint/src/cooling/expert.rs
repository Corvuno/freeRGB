//! Expert cooling settings: custom temperature sources, composite curves,
//! channel assignments, unrestricted control and the provider list. Editing
//! never writes hardware.

use super::curve::{explain, parse_number, short};
use super::{ask, connected, fans, locked, Ask, Shared, State};
use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::models::{index_of, keep_list, set_model};
use crate::ui::{CoolingExpert, EditorState, FormRow, NodeCard, ProviderRow, Tone};
use freergb_control::channels::{ChannelBinding, ChannelBindings, ChannelRole, ElectricalMode};
use freergb_control::curves::{CurveMixFunction, CurveNode, CurveSet};
use freergb_control::sensors::{MixFunction, SensorGraph, SensorNode};
use freergb_control::FanCurve;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::collections::BTreeMap;

/// Local copy of a daemon configuration with unsaved edits.
#[derive(Default)]
pub struct Editor<T> {
    pub draft: T,
    saved: Value,
    available: bool,
    json: String,
    json_error: Option<String>,
}

impl<T: Serialize + DeserializeOwned + Default> Editor<T> {
    fn poll(&mut self, value: &Value) {
        let dirty = self.dirty();
        let Ok(next) = serde_json::from_value::<T>(value.clone()) else {
            self.available = false;
            return;
        };
        self.available = true;
        // Through the type, so that both sides use the same number format.
        self.saved = json!(next);
        if !dirty {
            self.draft = next;
            self.json = pretty(&self.draft);
        }
    }
    fn dirty(&self) -> bool {
        self.json_error.is_some() || (!self.saved.is_null() && json!(self.draft) != self.saved)
    }
    fn discard(&mut self) {
        self.draft = serde_json::from_value(self.saved.clone()).unwrap_or_default();
        self.edited();
    }
    fn edited(&mut self) {
        self.json = pretty(&self.draft);
        self.json_error = None;
    }
    fn set_json(&mut self, text: &str) {
        self.json = text.to_owned();
        match serde_json::from_str(text) {
            Ok(draft) => {
                self.draft = draft;
                self.json_error = None;
            }
            Err(error) => self.json_error = Some(error.to_string()),
        }
    }
    fn state(&self, valid: Result<(), String>, online: bool, empty: String) -> EditorState {
        let error = self
            .json_error
            .clone()
            .or_else(|| valid.err().map(|e| explain(&e)))
            .unwrap_or_default();
        EditorState {
            dirty: self.dirty(),
            can_save: online && self.available && self.dirty() && error.is_empty(),
            error: error.into(),
            json: self.json.as_str().into(),
            empty: empty.into(),
        }
    }
}

fn pretty<T: Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

#[derive(Default)]
pub struct Editors {
    sensors: Editor<SensorGraph>,
    curves: Editor<CurveSet>,
    bindings: Editor<ChannelBindings>,
}

const SENSORS: i32 = 0;
const CURVES: i32 = 1;

/// One edit of a node field.
enum Edit {
    Text(String),
    Choice(usize),
    On(bool),
}

/// Lists a node can refer to.
struct Lists {
    /// Source key and label of every cached temperature.
    sources: Vec<(String, String)>,
    curve: FanCurve,
}

fn lists(ctx: &Ctx, state: &State) -> Lists {
    let sources: BTreeMap<String, String> =
        serde_json::from_value(ctx.slice("sensor_sources")).unwrap_or_default();
    Lists {
        sources: sources.into_iter().collect(),
        curve: state.curve.clone(),
    }
}

fn number(key: &str, label: &str, value: f32, unit: &str) -> FormRow {
    FormRow {
        key: key.into(),
        label: t(label).into(),
        text: short_exact(value).into(),
        unit: unit.into(),
        ..FormRow::default()
    }
}

/// Up to two decimals, without trailing zeros.
fn short_exact(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn choice(key: &str, label: &str, options: Vec<String>, selected: i32) -> FormRow {
    FormRow {
        key: key.into(),
        kind: 1,
        label: t(label).into(),
        options: keep_list(None, options),
        selected,
        ..FormRow::default()
    }
}

fn toggle(key: String, label: String, on: bool) -> FormRow {
    FormRow {
        key: key.into(),
        kind: 2,
        label: label.into(),
        on,
        ..FormRow::default()
    }
}

/// A sensor choice; one that is gone stays visible as unavailable.
fn sensor_choice(sources: &[(String, String)], current: &str) -> FormRow {
    let mut labels: Vec<String> = sources.iter().map(|s| s.1.clone()).collect();
    let selected = sources
        .iter()
        .position(|s| s.0 == current)
        .unwrap_or_else(|| {
            labels.push(format!(
                "{} · {current}",
                t("cooling.sensorsSection.unavailableSensor")
            ));
            labels.len() - 1
        });
    choice(
        "sensor",
        "cooling.compositeCurvesSection.sensor",
        labels,
        selected as i32,
    )
}

fn others<'a, V>(nodes: &'a BTreeMap<String, V>, name: &str) -> Vec<&'a String> {
    nodes.keys().filter(|n| *n != name).collect()
}

fn source_choice(names: &[&String], current: &str) -> FormRow {
    let names: Vec<String> = names.iter().map(|n| (*n).clone()).collect();
    let selected = index_of(&names, current);
    choice(
        "source",
        "cooling.sensorsSection.sourceNode",
        names,
        selected,
    )
}

const SENSOR_MIX: [(MixFunction, &str); 5] = [
    (MixFunction::Maximum, "cooling.sensorsSection.maximum"),
    (MixFunction::Minimum, "cooling.sensorsSection.minimum"),
    (MixFunction::Average, "cooling.sensorsSection.average"),
    (MixFunction::Sum, "cooling.sensorsSection.sum"),
    (
        MixFunction::Subtract,
        "cooling.sensorsSection.firstMinusOthers",
    ),
];
const CURVE_MIX: [(CurveMixFunction, &str); 4] = [
    (
        CurveMixFunction::Maximum,
        "cooling.compositeCurvesSection.maximum",
    ),
    (
        CurveMixFunction::Minimum,
        "cooling.compositeCurvesSection.minimum",
    ),
    (
        CurveMixFunction::Average,
        "cooling.compositeCurvesSection.average",
    ),
    (CurveMixFunction::Sum, "cooling.compositeCurvesSection.sum"),
];

fn function_choice<F: PartialEq>(all: &[(F, &str)], current: &F) -> FormRow {
    choice(
        "function",
        "cooling.sensorsSection.function",
        all.iter().map(|f| t(f.1)).collect(),
        all.iter().position(|f| f.0 == *current).unwrap_or(0) as i32,
    )
}

fn mix_rows(names: &[&String], sources: &[String]) -> Vec<FormRow> {
    names
        .iter()
        .map(|n| toggle(format!("in:{n}"), (*n).clone(), sources.contains(n)))
        .collect()
}

fn set_source(sources: &mut Vec<String>, key: &str, on: bool) {
    if let Some(name) = key.strip_prefix("in:") {
        sources.retain(|s| s != name);
        if on {
            sources.push(name.to_owned());
        }
    }
}

fn sensor_kind(node: &SensorNode) -> String {
    t(match node {
        SensorNode::Input { .. } => "cooling.sensorsSection.sensorInput",
        SensorNode::Offset { .. } => "cooling.sensorsSection.correction",
        SensorNode::Mix { .. } => "cooling.sensorsSection.combination",
        SensorNode::TimeAverage { .. } => "cooling.sensorsSection.rollingAverage",
    })
}

fn sensor_rows(graph: &SensorGraph, name: &str, lists: &Lists) -> Vec<FormRow> {
    let names = others(&graph.nodes, name);
    match &graph.nodes[name] {
        SensorNode::Input { source } => vec![sensor_choice(&lists.sources, source)],
        SensorNode::Offset {
            source,
            amount,
            proportional,
        } => vec![
            source_choice(&names, source),
            number(
                "amount",
                "cooling.sensorsSection.amount",
                *amount as f32,
                if *proportional { "%" } else { "°C" },
            ),
            choice(
                "unit",
                "cooling.sensorsSection.unit",
                vec!["°C".into(), "%".into()],
                i32::from(*proportional),
            ),
        ],
        SensorNode::TimeAverage { source, window_ms } => vec![
            source_choice(&names, source),
            number(
                "window",
                "cooling.sensorsSection.windowInSeconds",
                *window_ms as f32 / 1000.0,
                "s",
            ),
        ],
        SensorNode::Mix { sources, function } => {
            let mut rows = vec![function_choice(&SENSOR_MIX, function)];
            // The order matters for "first minus others".
            rows.push(note(sources.join(" → ")));
            rows.extend(mix_rows(&names, sources));
            rows
        }
    }
}

fn note(text: String) -> FormRow {
    FormRow {
        kind: 5,
        label: text.into(),
        ..FormRow::default()
    }
}

/// Parses and limits a typed number; nonsense leaves the value alone.
fn typed(edit: &Edit, old: f32, low: f32, high: f32) -> f32 {
    match edit {
        Edit::Text(text) => parse_number(text).map_or(old, |v| v.clamp(low, high)),
        _ => old,
    }
}

fn picked<T: Clone>(edit: &Edit, list: &[T]) -> Option<T> {
    match edit {
        Edit::Choice(i) => list.get(*i).cloned(),
        _ => None,
    }
}

fn edit_sensor(graph: &mut SensorGraph, name: &str, key: &str, edit: &Edit, lists: &Lists) {
    let names: Vec<String> = others(&graph.nodes, name).into_iter().cloned().collect();
    let Some(node) = graph.nodes.get_mut(name) else {
        return;
    };
    match (node, key) {
        (SensorNode::Input { source }, _) => {
            if let Some((key, _)) = picked(edit, &lists.sources) {
                *source = key;
            }
        }
        (SensorNode::Offset { source, .. } | SensorNode::TimeAverage { source, .. }, "source") => {
            if let Some(name) = picked(edit, &names) {
                *source = name;
            }
        }
        (SensorNode::Offset { amount, .. }, "amount") => {
            *amount = f64::from(typed(edit, *amount as f32, -200.0, 200.0));
        }
        (SensorNode::Offset { proportional, .. }, "unit") => {
            *proportional = matches!(edit, Edit::Choice(1));
        }
        (SensorNode::TimeAverage { window_ms, .. }, "window") => {
            let seconds = typed(edit, *window_ms as f32 / 1000.0, 1.0, 600.0);
            *window_ms = (seconds * 1000.0) as u64;
        }
        (SensorNode::Mix { function, .. }, "function") => {
            if let Some((f, _)) = picked(edit, &SENSOR_MIX) {
                *function = f;
            }
        }
        (SensorNode::Mix { sources, .. }, key) => {
            set_source(sources, key, matches!(edit, Edit::On(true)));
        }
        _ => {}
    }
}

fn curve_kind(node: &CurveNode) -> &'static str {
    match node {
        CurveNode::Graph { .. } => "cooling.compositeCurvesSection.graphCurve",
        CurveNode::Linear { .. } => "cooling.compositeCurvesSection.linear",
        CurveNode::Equilibrium { .. } => "cooling.compositeCurvesSection.adaptiveEquilibrium",
        CurveNode::Constant { .. } => "cooling.compositeCurvesSection.constant",
        CurveNode::Trigger { .. } => "cooling.compositeCurvesSection.twoThresholdTrigger",
        CurveNode::Mix { .. } => "cooling.compositeCurvesSection.mix",
        CurveNode::Follow { .. } => "cooling.compositeCurvesSection.follow",
    }
}

/// Numbers of a node as `(field, label, unit, low, high)`; the field names are
/// those of the daemon's JSON, so one function can edit all of them.
fn curve_numbers(
    node: &CurveNode,
) -> &'static [(&'static str, &'static str, &'static str, f32, f32)] {
    match node {
        CurveNode::Linear { .. } => &[
            (
                "min_c",
                "cooling.compositeCurvesSection.from",
                "°C",
                0.0,
                110.0,
            ),
            (
                "min_percent",
                "cooling.compositeCurvesSection.min",
                "%",
                0.0,
                100.0,
            ),
            (
                "max_c",
                "cooling.compositeCurvesSection.to",
                "°C",
                0.0,
                110.0,
            ),
            (
                "max_percent",
                "cooling.compositeCurvesSection.max",
                "%",
                0.0,
                100.0,
            ),
            (
                "critical_c",
                "cooling.compositeCurvesSection.critical",
                "°C",
                40.0,
                110.0,
            ),
        ],
        CurveNode::Equilibrium { .. } => &[
            ("target_c", "cooling.expert.target", "°C", 20.0, 100.0),
            (
                "critical_c",
                "cooling.compositeCurvesSection.critical",
                "°C",
                40.0,
                110.0,
            ),
            (
                "min_percent",
                "cooling.compositeCurvesSection.min",
                "%",
                0.0,
                100.0,
            ),
            (
                "max_percent",
                "cooling.compositeCurvesSection.max",
                "%",
                0.0,
                100.0,
            ),
            (
                "gain_percent_per_c",
                "cooling.compositeCurvesSection.gain",
                "%/°C",
                0.1,
                20.0,
            ),
            (
                "max_change_percent_per_s",
                "cooling.compositeCurvesSection.maxChange",
                "%/s",
                0.1,
                50.0,
            ),
            (
                "trend_s",
                "cooling.compositeCurvesSection.lookAhead",
                "s",
                0.0,
                120.0,
            ),
        ],
        CurveNode::Constant { .. } => &[(
            "percent",
            "cooling.compositeCurvesSection.duty",
            "%",
            0.0,
            100.0,
        )],
        CurveNode::Trigger { .. } => &[
            (
                "idle_c",
                "cooling.compositeCurvesSection.idleTemperature",
                "°C",
                0.0,
                110.0,
            ),
            (
                "idle_percent",
                "cooling.compositeCurvesSection.idleDuty",
                "%",
                0.0,
                100.0,
            ),
            (
                "load_c",
                "cooling.compositeCurvesSection.loadTemperature",
                "°C",
                0.0,
                110.0,
            ),
            (
                "load_percent",
                "cooling.compositeCurvesSection.loadDuty",
                "%",
                0.0,
                100.0,
            ),
            (
                "critical_c",
                "cooling.compositeCurvesSection.critical",
                "°C",
                40.0,
                110.0,
            ),
            (
                "hold_ms",
                "cooling.compositeCurvesSection.hold",
                "ms",
                0.0,
                600_000.0,
            ),
        ],
        CurveNode::Follow { .. } => &[
            ("scale", "cooling.expert.scale", "×", 0.0, 4.0),
            (
                "offset_percent",
                "cooling.liveSession.offset",
                "%",
                -100.0,
                100.0,
            ),
        ],
        CurveNode::Graph { .. } | CurveNode::Mix { .. } => &[],
    }
}

fn curve_rows(set: &CurveSet, name: &str, lists: &Lists) -> Vec<FormRow> {
    let names = others(&set.nodes, name);
    let node = &set.nodes[name];
    let mut rows = Vec::new();
    match node {
        CurveNode::Graph { sensor, curve } => {
            rows.push(sensor_choice(&lists.sources, sensor));
            rows.push(note(tf(
                "cooling.expert.graph",
                &[
                    ("count", &curve.points.len().to_string()),
                    ("critical", &short(curve.critical_c)),
                ],
            )));
            rows.push(FormRow {
                key: "use".into(),
                kind: 4,
                label: t("cooling.expert.useCurve").into(),
                ..FormRow::default()
            });
        }
        CurveNode::Linear { sensor, .. }
        | CurveNode::Equilibrium { sensor, .. }
        | CurveNode::Trigger { sensor, .. } => rows.push(sensor_choice(&lists.sources, sensor)),
        CurveNode::Mix { sources, function } => {
            rows.push(function_choice(&CURVE_MIX, function));
            rows.extend(mix_rows(&names, sources));
        }
        CurveNode::Follow { source, .. } => rows.push(source_choice(&names, source)),
        CurveNode::Constant { .. } => {}
    }
    let values = json!(node);
    rows.extend(curve_numbers(node).iter().map(|(key, label, unit, _, _)| {
        number(
            key,
            label,
            values[*key].as_f64().unwrap_or(0.0) as f32,
            unit,
        )
    }));
    rows
}

fn edit_curve(set: &mut CurveSet, name: &str, key: &str, edit: &Edit, lists: &Lists) {
    let names: Vec<String> = others(&set.nodes, name).into_iter().cloned().collect();
    let Some(node) = set.nodes.get_mut(name) else {
        return;
    };
    if let Some((_, _, _, low, high)) = curve_numbers(node).iter().find(|f| f.0 == key) {
        let mut value = json!(node);
        let old = value[key].as_f64().unwrap_or(0.0) as f32;
        let next = typed(edit, old, *low, *high);
        value[key] = if key == "hold_ms" {
            json!(next as u64)
        } else {
            json!(next)
        };
        if let Ok(next) = serde_json::from_value(value) {
            *node = next;
        }
        return;
    }
    match (node, key) {
        (
            CurveNode::Graph { sensor, .. }
            | CurveNode::Linear { sensor, .. }
            | CurveNode::Equilibrium { sensor, .. }
            | CurveNode::Trigger { sensor, .. },
            "sensor",
        ) => {
            if let Some((key, _)) = picked(edit, &lists.sources) {
                *sensor = key;
            }
        }
        (CurveNode::Graph { curve, .. }, "use") => *curve = lists.curve.clone(),
        (CurveNode::Mix { function, .. }, "function") => {
            if let Some((f, _)) = picked(edit, &CURVE_MIX) {
                *function = f;
            }
        }
        (CurveNode::Mix { sources, .. }, key) => {
            set_source(sources, key, matches!(edit, Edit::On(true)));
        }
        (CurveNode::Follow { source, .. }, "source") => {
            if let Some(name) = picked(edit, &names) {
                *source = name;
            }
        }
        _ => {}
    }
}

fn next_name<V>(nodes: &BTreeMap<String, V>, prefix: &str) -> String {
    (1..)
        .map(|i| format!("{prefix}_{i}"))
        .find(|n| !nodes.contains_key(n))
        .expect("endless range")
}

/// What "Add" offers for custom sources: every cached input, then nodes that
/// build on an existing one.
fn new_sensors(graph: &SensorGraph, lists: &Lists) -> Vec<(String, SensorNode)> {
    if graph.nodes.len() >= 128 {
        return Vec::new();
    }
    let mut out: Vec<_> = lists
        .sources
        .iter()
        .map(|(key, label)| {
            (
                format!("{}: {label}", t("cooling.sensorsSection.sensorInput")),
                SensorNode::Input {
                    source: key.clone(),
                },
            )
        })
        .collect();
    if let Some(first) = graph.nodes.keys().next() {
        let nodes = [
            SensorNode::Offset {
                source: first.clone(),
                amount: 0.0,
                proportional: false,
            },
            SensorNode::Mix {
                sources: vec![first.clone()],
                function: MixFunction::Maximum,
            },
            SensorNode::TimeAverage {
                source: first.clone(),
                window_ms: 10_000,
            },
        ];
        out.extend(nodes.map(|n| (sensor_kind(&n), n)));
    }
    out
}

fn new_curves(set: &CurveSet, lists: &Lists) -> Vec<(String, CurveNode)> {
    if set.nodes.len() >= 64 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some((sensor, _)) = lists.sources.first() {
        let sensor = || sensor.clone();
        out.extend([
            CurveNode::Graph {
                sensor: sensor(),
                curve: lists.curve.clone(),
            },
            CurveNode::Linear {
                sensor: sensor(),
                min_c: 35.0,
                max_c: 75.0,
                min_percent: 40.0,
                max_percent: 100.0,
                critical_c: 85.0,
            },
            CurveNode::Equilibrium {
                sensor: sensor(),
                target_c: 65.0,
                critical_c: 85.0,
                min_percent: 40.0,
                max_percent: 100.0,
                gain_percent_per_c: 1.0,
                max_change_percent_per_s: 2.0,
                trend_s: 10.0,
            },
            CurveNode::Trigger {
                sensor: sensor(),
                idle_c: 50.0,
                load_c: 65.0,
                idle_percent: 40.0,
                load_percent: 80.0,
                critical_c: 85.0,
                hold_ms: 5000,
            },
        ]);
    }
    out.push(CurveNode::Constant { percent: 60.0 });
    if let Some(first) = set.nodes.keys().next() {
        out.push(CurveNode::Mix {
            sources: vec![first.clone()],
            function: CurveMixFunction::Maximum,
        });
        out.push(CurveNode::Follow {
            source: first.clone(),
            scale: 1.0,
            offset_percent: 0.0,
        });
    }
    out.into_iter().map(|n| (t(curve_kind(&n)), n)).collect()
}

/// Controls without an assignment. A new one starts as a pump, which is never
/// slowed down, until the user says that it is a fan.
fn new_bindings(config: &ChannelBindings, channels: &Value) -> Vec<(String, ChannelBinding)> {
    let text = |c: &Value, key: &str| c[key].as_str().unwrap_or_default().to_owned();
    channels
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["kind"] == "control"
                && c["control_available"] == true
                && !config
                    .bindings
                    .iter()
                    .any(|b| c["id"] == b.control_id.as_str())
        })
        .filter(|_| config.bindings.len() < 128)
        .map(|c| {
            (
                format!(
                    "{} {} · {}",
                    t("cooling.channelBindings.assign"),
                    text(c, "name"),
                    text(c, "device_id")
                ),
                ChannelBinding {
                    provider: text(c, "provider"),
                    device_id: text(c, "device_id"),
                    control_id: text(c, "id"),
                    tachometer_id: None,
                    header: String::new(),
                    role: ChannelRole::Pump,
                    electrical_mode: ElectricalMode::Unknown,
                },
            )
        })
        .collect()
}

const MODES: [(ElectricalMode, &str); 3] = [
    (
        ElectricalMode::Unknown,
        "cooling.channelBindings.unknownMode",
    ),
    (
        ElectricalMode::Pwm,
        "cooling.channelBindings.pwmAnnotationOnly",
    ),
    (
        ElectricalMode::Dc,
        "cooling.channelBindings.dcAnnotationOnly",
    ),
];

/// RPM sensors on the same device, `(id, label)`.
fn tachometers(binding: &ChannelBinding, channels: &Value) -> Vec<(String, String)> {
    channels
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["kind"] == "fan"
                && c["provider"] == binding.provider.as_str()
                && c["device_id"] == binding.device_id.as_str()
        })
        .filter_map(|c| {
            let id = c["id"].as_str()?;
            let rpm = c["reading"]["value"].as_f64();
            Some((
                id.to_owned(),
                format!(
                    "{} · {} RPM · {id}",
                    c["name"].as_str().unwrap_or_default(),
                    rpm.map_or("–".to_owned(), |v| format!("{v:.0}")),
                ),
            ))
        })
        .collect()
}

fn binding_rows(binding: &ChannelBinding, channels: &Value) -> Vec<FormRow> {
    let tachs = tachometers(binding, channels);
    let mut labels = vec![t("cooling.channelBindings.noRpmAssigned")];
    labels.extend(tachs.iter().map(|x| x.1.clone()));
    let tach = binding.tachometer_id.as_ref().map_or(0, |id| {
        tachs.iter().position(|x| x.0 == *id).map_or_else(
            || {
                labels.push(id.clone());
                labels.len() - 1
            },
            |i| i + 1,
        )
    });
    vec![
        FormRow {
            key: "header".into(),
            kind: 3,
            label: t("cooling.channelBindings.headerName").into(),
            text: binding.header.as_str().into(),
            ..FormRow::default()
        },
        choice(
            "role",
            "cooling.channelBindings.channelRole",
            vec![
                t("cooling.channelBindings.fan"),
                t("cooling.channelBindings.pump"),
            ],
            i32::from(binding.role == ChannelRole::Pump),
        ),
        choice(
            "tach",
            "cooling.channelBindings.assignedRpmSensor",
            labels,
            tach as i32,
        ),
        choice(
            "mode",
            "cooling.channelBindings.electricalModeAnnotation",
            MODES.iter().map(|m| t(m.1)).collect(),
            MODES
                .iter()
                .position(|m| m.0 == binding.electrical_mode)
                .unwrap_or(0) as i32,
        ),
    ]
}

fn edit_binding(binding: &mut ChannelBinding, key: &str, edit: &Edit, channels: &Value) {
    match (key, edit) {
        ("header", Edit::Text(text)) => binding.header = text.clone(),
        ("role", Edit::Choice(i)) => {
            binding.role = if *i == 0 {
                ChannelRole::Fan
            } else {
                ChannelRole::Pump
            }
        }
        ("tach", Edit::Choice(0)) => binding.tachometer_id = None,
        ("tach", Edit::Choice(i)) => {
            if let Some((id, _)) = tachometers(binding, channels).get(i - 1) {
                binding.tachometer_id = Some(id.clone());
            }
        }
        ("mode", edit) => {
            if let Some((mode, _)) = picked(edit, &MODES) {
                binding.electrical_mode = mode;
            }
        }
        _ => {}
    }
}

/// Reuses the rows of a shown card, so a field being edited keeps its focus.
fn keep_rows(old: Option<ModelRc<FormRow>>, mut next: Vec<FormRow>) -> ModelRc<FormRow> {
    let same = old.as_ref().is_some_and(|old| {
        old.row_count() == next.len()
            && old
                .iter()
                .zip(&next)
                .all(|(a, b)| a.key == b.key && a.kind == b.kind)
    });
    let Some(old) = old.filter(|_| same) else {
        return ModelRc::new(VecModel::from(next));
    };
    for (i, row) in next.iter_mut().enumerate() {
        let Some(shown) = old.row_data(i) else {
            continue;
        };
        if shown.options.iter().eq(row.options.iter()) {
            row.options = shown.options.clone();
        }
        if shown != *row {
            old.set_row_data(i, row.clone());
        }
    }
    old
}

struct Card {
    title: String,
    subtitle: String,
    output: String,
    tone: Tone,
    rows: Vec<FormRow>,
}

fn show_cards(old: &ModelRc<NodeCard>, next: Vec<Card>, set: impl FnOnce(ModelRc<NodeCard>)) {
    let cards = next
        .into_iter()
        .enumerate()
        .map(|(i, card)| {
            let shown = old.row_data(i).filter(|o| o.title == card.title.as_str());
            NodeCard {
                id: card.title.as_str().into(),
                title: card.title.into(),
                subtitle: card.subtitle.into(),
                output: card.output.into(),
                tone: card.tone,
                rows: keep_rows(shown.map(|o| o.rows), card.rows),
            }
        })
        .collect();
    set_model(old, cards, set);
}

fn list(names: Vec<String>) -> Vec<SharedString> {
    names.into_iter().map(SharedString::from).collect()
}

fn unavailable(available: bool, key: &str) -> String {
    if available {
        String::new()
    } else {
        t(key)
    }
}

fn show_graphs(ctx: &Ctx, g: &CoolingExpert, state: &mut State) {
    let online = connected(ctx);
    let lists = lists(ctx, state);
    let editors = &mut state.editors;
    editors.sensors.poll(&ctx.slice("sensor_graph"));
    editors.curves.poll(&ctx.slice("curve_set"));
    let bindings = ctx.slice("cooling_bindings");
    editors.bindings.poll(&bindings["config"]);

    let values = ctx.slice("sensor_values");
    let graph = &editors.sensors.draft;
    let cards = graph
        .nodes
        .iter()
        .map(|(name, node)| {
            let reading = &values["values"][name];
            let value = reading["value"].as_f64();
            Card {
                title: name.clone(),
                subtitle: sensor_kind(node),
                output: match value {
                    Some(v) => format!("{v:.1} °C"),
                    None if reading.is_null() => String::new(),
                    None => t("monitoring.unavailable"),
                },
                tone: if value.is_some() {
                    Tone::Neutral
                } else {
                    Tone::Warning
                },
                rows: sensor_rows(graph, name, &lists),
            }
        })
        .collect();
    show_cards(&g.get_sensors(), cards, |m| g.set_sensors(m));
    g.set_sensors_state(editors.sensors.state(
        graph.validate(),
        online,
        if lists.sources.is_empty() {
            t("cooling.sensorsSection.noConnectedDeviceCurrentlyReportsATemperature")
        } else {
            String::new()
        },
    ));
    let kinds = new_sensors(graph, &lists)
        .into_iter()
        .map(|k| k.0)
        .collect();
    set_model(&g.get_sensor_kinds(), list(kinds), |m| {
        g.set_sensor_kinds(m)
    });

    let outputs = ctx.slice("curve_set_values");
    let set = &editors.curves.draft;
    let cards = set
        .nodes
        .iter()
        .map(|(name, node)| {
            let output = &outputs["outputs"][name];
            // A reply without the flag counts as fail-safe.
            let failsafe = output["failsafe"].as_bool().unwrap_or(true);
            let (output, tone) = match output["percent"].as_f64() {
                Some(p) if failsafe => (
                    format!("{p:.0} % · {}", t("cooling.expert.failsafe")),
                    Tone::Danger,
                ),
                Some(p) => (format!("{p:.0} %"), Tone::Neutral),
                None => (t("cooling.expert.notEvaluated"), Tone::Neutral),
            };
            Card {
                title: name.clone(),
                subtitle: t(curve_kind(node)),
                output,
                tone,
                rows: curve_rows(set, name, &lists),
            }
        })
        .collect();
    show_cards(&g.get_curves(), cards, |m| g.set_curves(m));
    g.set_curves_state(editors.curves.state(set.validate(), online, String::new()));
    let kinds = new_curves(set, &lists).into_iter().map(|k| k.0).collect();
    set_model(&g.get_curve_kinds(), list(kinds), |m| g.set_curve_kinds(m));

    let channels = ctx.slice("cooling_channels");
    let config = &editors.bindings.draft;
    let cards = config
        .bindings
        .iter()
        .map(|b| {
            let saved = bindings["assignments"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|a| a["control_id"] == b.control_id.as_str())
                .and_then(|a| a["state"].as_str());
            Card {
                title: b.control_id.clone(),
                subtitle: b.device_id.clone(),
                output: saved.map(fans::state_label).unwrap_or_default(),
                tone: Tone::Neutral,
                rows: binding_rows(b, &channels),
            }
        })
        .collect();
    show_cards(&g.get_bindings(), cards, |m| g.set_bindings(m));
    let mut note = unavailable(
        editors.bindings.available,
        "cooling.channelBindings.channelAssignmentsUnavailable",
    );
    if bindings["persistence_enabled"] == false {
        note = t("cooling.channelBindings.theDaemonIsRunningWithoutPersistentStorage");
    }
    let mut shown = editors.bindings.state(config.validate(), online, note);
    if let (true, Some(error)) = (shown.error.is_empty(), bindings["error"].as_str()) {
        shown.error = error.into();
    }
    g.set_bindings_state(shown);
    let kinds = new_bindings(config, &channels)
        .into_iter()
        .map(|k| k.0)
        .collect();
    set_model(&g.get_assignable(), list(kinds), |m| g.set_assignable(m));
}

fn show_providers(ctx: &Ctx, g: &CoolingExpert) {
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let providers = ctx.slice("providers");
    let rows = providers
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let status = text(p, "status");
            ProviderRow {
                name: text(p, "name").into(),
                detail: text(p, "message").into(),
                state: fans::state_label(&status).into(),
                tone: match status.as_str() {
                    "running" | "ready" => Tone::Success,
                    "disabled" => Tone::Neutral,
                    _ => Tone::Warning,
                },
            }
        })
        .collect();
    set_model(&g.get_providers(), rows, |m| g.set_providers(m));
    let channels = ctx.slice("cooling_channels");
    let rows = channels
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let value = c["reading"]["value"].as_f64();
            ProviderRow {
                name: text(c, "name").into(),
                detail: text(c, "id").into(),
                state: format!(
                    "{} {}",
                    value.map_or("–".to_owned(), |v| format!("{v:.0}")),
                    text(&c["reading"], "unit")
                )
                .into(),
                tone: Tone::Neutral,
            }
        })
        .collect();
    set_model(&g.get_channels(), rows, |m| g.set_channels(m));
}

fn show_unrestricted(ctx: &Ctx, g: &CoolingExpert, state: &State) {
    let support = ctx.slice("cooling_support");
    let channels = ctx.slice("cooling_channels");
    let enabled = support["unrestricted_enabled"] == true;
    let controls = fans::channels(&channels, "control");
    g.set_unrestricted_known(support.is_object());
    g.set_unrestricted(enabled);
    g.set_board_known(support["board_identity_available"] == true);
    let control = state.pick.control.as_str();
    g.set_control(
        controls
            .iter()
            .position(|c| c.0 == control)
            .map_or(-1, |i| i as i32),
    );
    set_model(
        &g.get_controls(),
        list(controls.into_iter().map(|c| c.1).collect()),
        |m| g.set_controls(m),
    );
    let name = channels
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["kind"] == "control" && c["reading"]["id"] == control)
        .and_then(|c| c["name"].as_str());
    let unlock = support["channels"][control]["unlock"]
        .as_str()
        .unwrap_or("none");
    let label = match unlock {
        "none" => String::new(),
        state => fans::state_label(state),
    };
    g.set_unlock_state(label.into());
    let named = |key: &str| tf(key, &[("p0", name.unwrap_or_default())]);
    g.set_unlock_hint(named("cooling.unrestrictedSection.typeTheChannelNameValueToConfirm").into());
    g.set_pump_hint(named("cooling.unrestrictedSection.pumpConfirmationTypePumpValue").into());
    g.set_confirmation(state.confirmation.clone().into());
    g.set_understood(state.understood);
    let ready = connected(ctx)
        && !locked(ctx)
        && enabled
        && name.is_some()
        && state.understood
        && !state.confirmation.trim().is_empty();
    g.set_can_unlock(ready && unlock == "none");
    g.set_can_pump(ready && unlock == "unlocked");
    g.set_can_revoke(connected(ctx) && name.is_some() && unlock != "none");
}

pub fn show(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<CoolingExpert>();
    g.set_connected(connected(ctx));
    show_graphs(ctx, &g, state);
    show_providers(ctx, &g);
    show_unrestricted(ctx, &g, state);
}

fn edit(ctx: &Ctx, shared: &Shared, area: i32, card: i32, key: &str, edit: Edit) {
    let mut s = shared.borrow_mut();
    let lists = lists(ctx, &s);
    let card = card as usize;
    let editors = &mut s.editors;
    match area {
        SENSORS => {
            let name = editors.sensors.draft.nodes.keys().nth(card).cloned();
            if let Some(name) = name {
                edit_sensor(&mut editors.sensors.draft, &name, key, &edit, &lists);
                editors.sensors.edited();
            }
        }
        CURVES => {
            let name = editors.curves.draft.nodes.keys().nth(card).cloned();
            if let Some(name) = name {
                edit_curve(&mut editors.curves.draft, &name, key, &edit, &lists);
                editors.curves.edited();
            }
        }
        _ => {
            if let Some(binding) = editors.bindings.draft.bindings.get_mut(card) {
                edit_binding(binding, key, &edit, &ctx.slice("cooling_channels"));
                editors.bindings.edited();
            }
        }
    }
    show(ctx, &mut s);
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<CoolingExpert>();
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_edit_text(move |area, card, key, v| {
        edit(&c, &s, area, card, &key, Edit::Text(v.into()));
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_edit_choice(move |area, card, key, v| {
        edit(&c, &s, area, card, &key, Edit::Choice(v.max(0) as usize));
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_edit_on(move |area, card, key, v| edit(&c, &s, area, card, &key, Edit::On(v)));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_press(move |area, card, key| edit(&c, &s, area, card, &key, Edit::On(true)));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_remove(move |area, card| {
        let mut s = s.borrow_mut();
        let card = card as usize;
        let e = &mut s.editors;
        match area {
            SENSORS => {
                if let Some(name) = e.sensors.draft.nodes.keys().nth(card).cloned() {
                    e.sensors.draft.nodes.remove(&name);
                    e.sensors.edited();
                }
            }
            CURVES => {
                if let Some(name) = e.curves.draft.nodes.keys().nth(card).cloned() {
                    e.curves.draft.nodes.remove(&name);
                    e.curves.edited();
                }
            }
            _ if card < e.bindings.draft.bindings.len() => {
                e.bindings.draft.bindings.remove(card);
                e.bindings.edited();
            }
            _ => {}
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_add(move |area, kind| {
        let mut s = s.borrow_mut();
        let lists = lists(&c, &s);
        let kind = kind.max(0) as usize;
        let e = &mut s.editors;
        match area {
            SENSORS => {
                let graph = &mut e.sensors.draft;
                if let Some((_, node)) = new_sensors(graph, &lists).into_iter().nth(kind) {
                    graph.nodes.insert(next_name(&graph.nodes, "sensor"), node);
                    e.sensors.edited();
                }
            }
            CURVES => {
                let set = &mut e.curves.draft;
                if let Some((_, node)) = new_curves(set, &lists).into_iter().nth(kind) {
                    set.nodes.insert(next_name(&set.nodes, "curve"), node);
                    e.curves.edited();
                }
            }
            _ => {
                let config = &mut e.bindings.draft;
                let all = new_bindings(config, &c.slice("cooling_channels"));
                if let Some((_, binding)) = all.into_iter().nth(kind) {
                    config.bindings.push(binding);
                    e.bindings.edited();
                }
            }
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_discard(move |area| {
        let mut s = s.borrow_mut();
        match area {
            SENSORS => s.editors.sensors.discard(),
            CURVES => s.editors.curves.discard(),
            _ => s.editors.bindings.discard(),
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_json(move |area, text| {
        let mut s = s.borrow_mut();
        match area {
            SENSORS => s.editors.sensors.set_json(&text),
            _ => s.editors.curves.set_json(&text),
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_save(move |area| {
        let s = s.borrow();
        let e = &s.editors;
        match area {
            SENSORS if e.sensors.json_error.is_none() && e.sensors.draft.validate().is_ok() => c
                .act(
                    "cooling.sensors.save",
                    json!({ "graph": e.sensors.draft }),
                    t("cooling.sensorsSection.temperatureSourcesSaved"),
                ),
            CURVES if e.curves.json_error.is_none() && e.curves.draft.validate().is_ok() => c.act(
                "cooling.curve_set.save",
                json!({ "set": e.curves.draft }),
                t("cooling.compositeCurvesSection.compositeCurvesSaved"),
            ),
            SENSORS | CURVES => {}
            _ if e.bindings.draft.validate().is_ok() => c.act(
                "cooling.bindings.save",
                json!({ "config": e.bindings.draft }),
                t("cooling.channelBindings.channelAnnotationsSaved"),
            ),
            _ => {}
        }
    });

    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_unrestricted(move |on| {
        if on {
            ask(
                &c,
                &mut s.borrow_mut(),
                Ask::Unrestricted,
                t("cooling.unrestrictedSection.unrestrictedControl"),
                t("cooling.unrestrictedSection.forHardwareFreergbHasNotTestedAn"),
                t("cooling.liveSession.continue"),
            );
        } else {
            c.act(
                "cooling.support.settings",
                json!({ "unrestricted_enabled": false }),
                "",
            );
        }
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_pick_control(move |i| {
        let mut s = s.borrow_mut();
        let id = fans::channels(&c.slice("cooling_channels"), "control")
            .into_iter()
            .nth(i.max(0) as usize)
            .map(|x| x.0)
            .unwrap_or_default();
        fans::pick_control(&mut s, id);
        super::refresh(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_confirmation(move |text| {
        let mut s = s.borrow_mut();
        s.confirmation = text.into();
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_understood(move |on| {
        let mut s = s.borrow_mut();
        s.understood = on;
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_unlock(move |pump| {
        let mut s = s.borrow_mut();
        if !s.understood || locked(&c) {
            return;
        }
        // The daemon compares the typed name.
        c.act(
            if pump {
                "cooling.channels.confirm_pump"
            } else {
                "cooling.channels.unlock"
            },
            json!({ "control_id": s.pick.control, "confirmation": s.confirmation }),
            "",
        );
        s.confirmation.clear();
        s.understood = false;
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_revoke(move || {
        c.act(
            "cooling.channels.revoke",
            json!({ "control_id": s.borrow().pick.control }),
            "",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some_lists() -> Lists {
        Lists {
            sources: vec![("a".into(), "CPU".into()), ("b".into(), "GPU".into())],
            curve: FanCurve::default(),
        }
    }

    #[test]
    fn every_offered_node_is_valid_and_every_number_can_be_edited() {
        let lists = some_lists();
        let mut set = CurveSet::default();
        for round in 0..2 {
            for (_, node) in new_curves(&set, &lists) {
                set.nodes.insert(next_name(&set.nodes, "curve"), node);
                set.validate().unwrap_or_else(|e| panic!("{round}: {e}"));
            }
        }
        for name in set.nodes.keys().cloned().collect::<Vec<_>>() {
            for (key, ..) in curve_numbers(&set.nodes[&name]) {
                assert!(json!(set.nodes[&name])[*key].is_number(), "{name} {key}");
                let mut next = set.clone();
                edit_curve(&mut next, &name, key, &Edit::Text("41,5".into()), &lists);
                assert_ne!(
                    json!(next.nodes[&name])[*key],
                    json!(set.nodes[&name])[*key],
                    "{name} {key}"
                );
            }
            assert!(!curve_rows(&set, &name, &lists).is_empty());
        }
        let mut graph = SensorGraph::default();
        for _ in 0..2 {
            for (_, node) in new_sensors(&graph, &lists) {
                graph.nodes.insert(next_name(&graph.nodes, "sensor"), node);
                graph.validate().unwrap();
            }
        }
        assert_eq!(graph.nodes.len(), 7);
        edit_sensor(&mut graph, "sensor_1", "sensor", &Edit::Choice(1), &lists);
        assert!(matches!(&graph.nodes["sensor_1"], SensorNode::Input { source } if source == "b"));
    }

    #[test]
    fn mixes_keep_the_order_in_which_sources_were_chosen() {
        let mut sources = vec!["a".to_owned()];
        set_source(&mut sources, "in:b", true);
        set_source(&mut sources, "in:a", false);
        set_source(&mut sources, "in:a", true);
        assert_eq!(sources, ["b", "a"]);
    }

    #[test]
    fn drafts_survive_polls_until_they_are_saved_or_discarded() {
        let mut e = Editor::<CurveSet>::default();
        let saved = json!({"nodes": {"a": {"type": "constant", "percent": 40.1}}});
        e.poll(&saved);
        assert!(!e.dirty());
        edit_curve(
            &mut e.draft,
            "a",
            "percent",
            &Edit::Text("55".into()),
            &some_lists(),
        );
        e.edited();
        e.poll(&saved);
        assert!(e.dirty());
        e.poll(&json!({"nodes": {"a": {"type": "constant", "percent": 55.0}}}));
        assert!(!e.dirty(), "saved by the daemon");
        e.set_json("{");
        assert!(e.dirty() && !e.state(Ok(()), true, String::new()).can_save);
        e.discard();
        assert!(!e.dirty());
        e.poll(&Value::Null);
        assert!(!e.state(Ok(()), true, String::new()).can_save);
    }

    #[test]
    fn a_new_assignment_is_treated_as_a_pump() {
        let channels = json!([
            {"kind": "control", "control_available": true, "provider": "mainboard.lhm", "device_id": "d", "id": "c", "name": "CPU"},
            {"kind": "fan", "provider": "mainboard.lhm", "device_id": "d", "id": "f", "name": "RPM", "reading": {"value": 900}}]);
        let mut config = ChannelBindings::default();
        let (_, mut binding) = new_bindings(&config, &channels).remove(0);
        assert_eq!(binding.role, ChannelRole::Pump);
        edit_binding(&mut binding, "tach", &Edit::Choice(1), &channels);
        assert_eq!(binding.tachometer_id.as_deref(), Some("f"));
        edit_binding(
            &mut binding,
            "header",
            &Edit::Text("CPU_FAN".into()),
            &channels,
        );
        config.bindings.push(binding);
        config.validate().unwrap();
        assert!(new_bindings(&config, &channels).is_empty());
    }

    #[test]
    fn a_lost_sensor_stays_visible() {
        let row = sensor_choice(&some_lists().sources, "gone");
        assert_eq!(row.selected, 2);
        assert!(row.options.row_data(2).unwrap().contains("gone"));
    }
}
