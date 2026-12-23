//! Import of a FanControl `userConfig.json` (docs/LOCAL_API.md,
//! "FanControl import"). Pure conversion: nothing here writes or starts.
//!
//! Safety: a fan enters the resulting profile only with its own confirmation
//! by the user, and the profile is only saved, never activated. Where freeRGB
//! cannot express a setting, it either keeps the fan faster than FanControl
//! did (and says so) or leaves the fan out. The format is read from files
//! FanControl writes; no FanControl code is used.
use crate::cooling_sessions::{temperature_sources, StartRequest};
use freergb_control::curves::{CurveMixFunction, CurveNode, CurveSet};
use freergb_control::{CurveInterpolation, CurvePoint, FanCurve};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 256;
/// Imported fans never go below this, whatever FanControl allowed.
const FLOOR: f32 = 40.0;
/// Temperature from which every imported curve requests 100 %.
const CRITICAL_C: f32 = 85.0;

/// The system the file is matched against.
#[derive(Default)]
pub struct Inventory {
    /// Native ids of controllable motherboard channels.
    pub controls: BTreeMap<String, String>,
    /// Native temperature id -> device id (for composite curve sources).
    pub temperatures: BTreeMap<String, String>,
    /// Controls bound as pump.
    pub pumps: BTreeSet<String>,
}

/// The user's decision for one FanControl control.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    /// `Identifier` of the control in the FanControl file.
    pub fan: String,
    pub control_id: String,
    pub rpm_id: String,
    pub confirmed_fan: bool,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub fan: String,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Fan {
    /// `Identifier` in the FanControl file.
    pub fan: String,
    pub name: String,
    /// `curve`, `manual` or `composite`; absent when it cannot be imported.
    pub mode: Option<&'static str>,
    pub problem: Option<String>,
    /// What changes compared with FanControl.
    pub notes: Vec<String>,
    /// The same control exists here; a suggestion, not a confirmation.
    pub suggested_control_id: Option<String>,
    pub suggested_rpm_id: Option<String>,
    /// Temperature sources in the file -> the same id here, if present.
    pub temperatures: BTreeMap<String, Option<String>>,
    /// Points of a single curve as they would run here.
    pub curve: Option<FanCurve>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub fans: Vec<Fan>,
    /// Parts of the file that are not imported.
    pub unknown: Vec<String>,
}

/// Result of a confirmed import.
pub struct Converted {
    pub assignments: Vec<StartRequest>,
    /// Composite nodes needed by the assignments.
    pub nodes: CurveSet,
    pub skipped: Vec<Skipped>,
    pub notes: Vec<String>,
    pub unknown: Vec<String>,
}

struct Document {
    controls: Vec<Value>,
    curves: BTreeMap<String, Value>,
    unknown: Vec<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str().filter(|s| !s.is_empty())
}
fn number(value: &Value, key: &str) -> Option<f32> {
    value[key]
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}
fn required(value: &Value, key: &str) -> Result<f32, String> {
    number(value, key).ok_or_else(|| format!("Curve has no number {key}"))
}

fn parse(input: &str) -> Result<Document, String> {
    if input.len() > MAX_BYTES {
        return Err("FanControl file too large".into());
    }
    let root: Value = serde_json::from_str(input.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Not a FanControl configuration: {e}"))?;
    let main = if root["Main"].is_object() {
        &root["Main"]
    } else {
        &root
    };
    let (Some(controls), Some(curves)) =
        (main["Controls"].as_array(), main["FanCurves"].as_array())
    else {
        return Err("Not a FanControl configuration (no Controls and FanCurves)".into());
    };
    if controls.len() > MAX_ENTRIES || curves.len() > MAX_ENTRIES {
        return Err("Too many controls or curves".into());
    }
    let mut unknown = Vec::new();
    for (key, value) in main.as_object().into_iter().flatten() {
        let used = matches!(key.as_str(), "Controls" | "FanCurves" | "FanSensors");
        let empty = value.as_array().is_some_and(Vec::is_empty) || value.is_null();
        if !used && !empty {
            unknown.push(format!("Section {key} is not imported"));
        }
    }
    let mut by_name = BTreeMap::new();
    for curve in curves {
        let Some(name) = text(curve, "Name") else {
            unknown.push("A curve without a name is not imported".into());
            continue;
        };
        if by_name.insert(name.to_owned(), curve.clone()).is_some() {
            return Err(format!("Two curves are called {name:?}"));
        }
    }
    Ok(Document {
        controls: controls.clone(),
        curves: by_name,
        unknown,
    })
}

/// FanControl's `"temperature,duty"` points as a curve freeRGB accepts: never
/// falling, never below `floor`, 100 % from [`CRITICAL_C`].
fn point_curve(
    mut points: Vec<(f32, f32)>,
    floor: f32,
    hysteresis_c: f32,
    notes: &mut Vec<String>,
) -> Result<FanCurve, String> {
    if points.is_empty() || points.len() > 62 {
        return Err("Curve needs 1..62 points".into());
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    let (mut highest, mut fell, mut raised) = (0.0_f32, false, false);
    for (t, duty) in points {
        fell |= duty < highest;
        highest = highest.max(duty).min(100.0);
        raised |= highest < floor;
        let point = (t.max(-20.0), highest.max(floor));
        match out.last_mut() {
            Some(last) if point.0 - last.0 < 0.05 => last.1 = point.1,
            _ => out.push(point),
        }
    }
    if fell {
        notes.push("The curve fell with rising temperature; it now holds the higher speed".into());
    }
    if raised {
        notes.push(format!(
            "Speeds below {floor:.0} % were raised to {floor:.0} %"
        ));
    }
    if out.last().is_some_and(|p| p.0 > CRITICAL_C) {
        // Keep the shape up to the critical temperature, which forces 100 %.
        let keep = out.partition_point(|p| p.0 <= CRITICAL_C);
        let after = out[keep];
        let at = match keep.checked_sub(1).map(|i| out[i]) {
            Some(before) => {
                before.1 + (after.1 - before.1) * (CRITICAL_C - before.0) / (after.0 - before.0)
            }
            None => after.1,
        };
        out.truncate(keep);
        if out.last().is_none_or(|p| CRITICAL_C - p.0 >= 0.05) {
            out.push((CRITICAL_C, at));
        }
        notes.push(format!("From {CRITICAL_C:.0} °C the fan runs at 100 %"));
    }
    if out.len() == 1 {
        let (t, duty) = out[0];
        let other = if t < CRITICAL_C { CRITICAL_C } else { 0.0 };
        out.push((other, duty));
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let curve = FanCurve {
        points: out
            .into_iter()
            .map(|(temperature_c, duty_percent)| CurvePoint {
                temperature_c,
                duty_percent,
            })
            .collect(),
        minimum_percent: floor,
        critical_c: CRITICAL_C,
        hysteresis_c: hysteresis_c.clamp(0.0, 10.0),
        max_rise_percent_per_s: None,
        max_fall_percent_per_s: None,
        interpolation: CurveInterpolation::Linear,
    };
    curve.validate()?;
    Ok(curve)
}

#[derive(Debug, PartialEq)]
enum Kind {
    Graph,
    Linear,
    Flat,
    Trigger,
    Mix,
    Sync,
    Auto,
    Unknown,
}

fn kind(curve: &Value) -> Kind {
    let has = |key: &str| !curve[key].is_null();
    if has("SelectedFanCurves") {
        Kind::Mix
    } else if has("SelectedControl") {
        Kind::Sync
    } else if has("LoadFanSpeed") {
        Kind::Trigger
    } else if has("Deadband") {
        Kind::Auto
    } else if has("Points") {
        Kind::Graph
    } else if has("MaximumFanSpeed") {
        Kind::Linear
    } else if has("Percent") {
        Kind::Flat
    } else {
        Kind::Unknown
    }
}

fn source_of(curve: &Value) -> Result<String, String> {
    text(&curve["SelectedTempSource"], "Identifier")
        .map(str::to_owned)
        .ok_or_else(|| "Curve has no temperature source".into())
}

/// Points of a graph or linear curve.
fn curve_points(curve: &Value) -> Result<Vec<(f32, f32)>, String> {
    if number(curve, "CommandMode").unwrap_or(0.0) != 0.0 {
        return Err("Curves in RPM are not supported, only percent".into());
    }
    if kind(curve) == Kind::Linear {
        let low = (
            required(curve, "MinimumTemperature")?,
            required(curve, "MinimumFanSpeed")?,
        );
        let high = (
            required(curve, "MaximumTemperature")?,
            required(curve, "MaximumFanSpeed")?,
        );
        return Ok(vec![low, high]);
    }
    curve["Points"]
        .as_array()
        .ok_or("Curve has no points")?
        .iter()
        .map(|point| {
            point
                .as_str()
                .and_then(|p| p.split_once(','))
                .and_then(|(t, d)| Some((t.trim().parse().ok()?, d.trim().parse().ok()?)))
                .filter(|(t, d): &(f32, f32)| t.is_finite() && d.is_finite())
                .ok_or_else(|| "Unreadable curve point".to_owned())
        })
        .collect()
}

fn hysteresis(curve: &Value) -> f32 {
    number(&curve["HysteresisConfig"], "HysteresisValueDown").unwrap_or(0.0)
}

fn mix_function(curve: &Value) -> Result<CurveMixFunction, String> {
    let value = &curve["SelectedMixFunction"];
    let named = value.as_str().map(str::to_ascii_lowercase);
    match (value.as_u64(), named.as_deref()) {
        (Some(0), _) | (_, Some("max")) => Ok(CurveMixFunction::Maximum),
        (Some(2), _) | (_, Some("average")) => Ok(CurveMixFunction::Average),
        (_, Some("min")) => Ok(CurveMixFunction::Minimum),
        (_, Some("sum")) => Ok(CurveMixFunction::Sum),
        // The numbers 1 and 3 are not documented; guessing could slow a fan.
        _ => Err(format!("Mix function {value} is not supported")),
    }
}

struct Builder<'a> {
    document: &'a Document,
    inventory: &'a Inventory,
    /// FanControl temperature id -> local id, chosen by the user.
    temperatures: &'a BTreeMap<String, String>,
    taken: BTreeSet<String>,
    nodes: CurveSet,
}

impl Builder<'_> {
    /// Fixed and combined speeds still need a supervising temperature (100 %
    /// when critical or lost): the processor's, if there is one.
    fn guard_temperature(&self) -> Result<String, String> {
        let ids = &self.inventory.temperatures;
        ids.keys()
            .find(|id| id.starts_with("/amdcpu/") || id.starts_with("/intelcpu/"))
            .or_else(|| ids.keys().next())
            .cloned()
            .ok_or_else(|| "No temperature sensor is present here".into())
    }

    fn local_temperature(&self, source: &str) -> Result<String, String> {
        let local = self
            .temperatures
            .get(source)
            .map_or(source, String::as_str)
            .to_owned();
        let parts = temperature_sources(&local)
            .map_err(|_| format!("Choose a temperature sensor for {source}"))?;
        match parts
            .iter()
            .find(|p| !self.inventory.temperatures.contains_key(**p))
        {
            Some(missing) => Err(format!("Temperature sensor {missing} is not present here")),
            None => Ok(local),
        }
    }

    fn sensor_key(&self, source: &str) -> Result<String, String> {
        let local = self.local_temperature(source)?;
        let device = self
            .inventory
            .temperatures
            .get(&local)
            .ok_or("A combined curve needs exactly one sensor per source")?;
        serde_json::to_string(&(device, &local)).map_err(|e| e.to_string())
    }

    fn new_name(&self) -> String {
        (1..)
            .map(|i| format!("fc-{i}"))
            .find(|n| !self.taken.contains(n) && !self.nodes.nodes.contains_key(n))
            .expect("free name")
    }

    /// Adds the node for curve `name` (and its sources) to the composite set.
    fn node(
        &mut self,
        name: &str,
        seen: &mut Vec<String>,
        notes: &mut Vec<String>,
    ) -> Result<String, String> {
        if seen.len() > 8 || seen.iter().any(|s| s == name) {
            return Err(format!(
                "Curve {name:?} refers back to itself or too deeply"
            ));
        }
        let document = self.document;
        let curve = document
            .curves
            .get(name)
            .ok_or_else(|| format!("Curve {name:?} is missing from the file"))?;
        seen.push(name.to_owned());
        let node = match kind(curve) {
            Kind::Graph | Kind::Linear => CurveNode::Graph {
                sensor: self.sensor_key(&source_of(curve)?)?,
                curve: point_curve(curve_points(curve)?, FLOOR, hysteresis(curve), notes)?,
            },
            Kind::Flat => CurveNode::Constant {
                percent: flat_percent(curve, FLOOR, notes)?,
            },
            Kind::Trigger => {
                let idle_c = required(curve, "IdleTemperature")?;
                let load_c = required(curve, "LoadTemperature")?.min(CRITICAL_C);
                let idle = required(curve, "IdleFanSpeed")?.clamp(FLOOR, 100.0);
                let load = required(curve, "LoadFanSpeed")?.clamp(FLOOR, 100.0);
                if number(curve, "IdleFanSpeed").is_some_and(|v| v < FLOOR) {
                    notes.push(format!("Speeds below {FLOOR:.0} % were raised"));
                }
                CurveNode::Trigger {
                    sensor: self.sensor_key(&source_of(curve)?)?,
                    idle_c,
                    load_c,
                    idle_percent: idle.min(load),
                    load_percent: load.max(idle),
                    critical_c: CRITICAL_C,
                    hold_ms: 0,
                }
            }
            Kind::Mix => {
                let function = mix_function(curve)?;
                let mut sources = Vec::new();
                for source in curve["SelectedFanCurves"]
                    .as_array()
                    .ok_or("Mix without curves")?
                {
                    let source = text(source, "Name").ok_or("Mix without curve names")?;
                    sources.push(self.node(source, seen, notes)?);
                }
                CurveNode::Mix { sources, function }
            }
            Kind::Sync => {
                let target = text(&curve["SelectedControl"], "Identifier")
                    .ok_or("Sync curve without a control")?;
                let followed = document
                    .controls
                    .iter()
                    .find(|c| c["Identifier"] == target)
                    .and_then(|c| text(&c["SelectedFanCurve"], "Name"))
                    .ok_or("Sync curve follows a control without a curve")?;
                let source = self.node(followed, seen, notes)?;
                let offset = number(curve, "SelectedOffset").unwrap_or(0.0);
                let proportional = curve["Proportional"] == true;
                CurveNode::Follow {
                    source,
                    scale: if proportional {
                        (1.0 + offset / 100.0).clamp(0.0, 4.0)
                    } else {
                        1.0
                    },
                    offset_percent: if proportional {
                        0.0
                    } else {
                        offset.clamp(-100.0, 100.0)
                    },
                }
            }
            Kind::Auto => return Err("Auto curves are not supported".into()),
            Kind::Unknown => return Err(format!("Curve {name:?} is of an unknown type")),
        };
        seen.pop();
        let key = self.new_name();
        self.nodes.nodes.insert(key.clone(), node);
        Ok(key)
    }

    fn request(
        &mut self,
        control: &Value,
        notes: &mut Vec<String>,
    ) -> Result<StartRequest, String> {
        // Settings without an equivalent here.
        if number(control, "SelectedStop").is_some_and(|v| v > 0.0) {
            notes.push("Fan stop is not imported".into());
        }
        if number(control, "SelectedStart").is_some_and(|v| v > 0.0) {
            notes.push("The start speed is not imported".into());
        }
        let floor = number(control, "MinimumPercent")
            .unwrap_or(0.0)
            .clamp(FLOOR, 100.0);
        let offset = number(control, "SelectedOffset").unwrap_or(0.0);
        let mut request: StartRequest = serde_json::from_value(json!({
            "mode": "manual", "control_id": "", "temperature_id": "", "rpm_id": "",
            "confirmed_fan": false, "curve": null, "critical_c": null,
        }))
        .map_err(|e| e.to_string())?;
        if control["ManualControl"] == true {
            let duty = number(control, "ManualControlValue").ok_or("Manual speed is missing")?;
            request.duty_percent = Some(at_least(duty, floor, notes));
            request.temperature_id = self.guard_temperature()?;
            return Ok(request);
        }
        let name = text(&control["SelectedFanCurve"], "Name").ok_or("No curve is selected")?;
        let document = self.document;
        let curve = document
            .curves
            .get(name)
            .ok_or_else(|| format!("Curve {name:?} is missing from the file"))?;
        match kind(curve) {
            Kind::Graph | Kind::Linear => {
                request.mode = "curve".into();
                request.temperature_id = self.local_temperature(&source_of(curve)?)?;
                let points = curve_points(curve)?
                    .into_iter()
                    .map(|(t, d)| (t, d + offset))
                    .collect();
                request.curve = Some(point_curve(points, floor, hysteresis(curve), notes)?);
            }
            Kind::Flat => {
                let duty = flat_percent(curve, 0.0, notes)? + offset;
                request.duty_percent = Some(at_least(duty, floor, notes));
                request.temperature_id = self.guard_temperature()?;
            }
            _ => {
                request.mode = "composite".into();
                // Nothing is kept of a tree that fails half way.
                let before = self.nodes.clone();
                let mut output = match self.node(name, &mut Vec::new(), notes) {
                    Ok(output) => output,
                    Err(error) => {
                        self.nodes = before;
                        return Err(error);
                    }
                };
                if offset != 0.0 || floor > FLOOR {
                    let key = self.new_name();
                    self.nodes.nodes.insert(
                        key.clone(),
                        CurveNode::Follow {
                            source: output,
                            scale: 1.0,
                            offset_percent: offset.clamp(-100.0, 100.0),
                        },
                    );
                    output = key;
                    if floor > FLOOR {
                        notes.push(format!("The minimum of {floor:.0} % is not imported"));
                    }
                }
                request.composite_output = Some(output);
                request.temperature_id = self.guard_temperature()?;
            }
        }
        Ok(request)
    }
}

fn flat_percent(curve: &Value, floor: f32, notes: &mut Vec<String>) -> Result<f32, String> {
    let percent = required(curve, "Percent")?.clamp(0.0, 100.0);
    if percent < floor {
        notes.push(format!(
            "Speeds below {floor:.0} % were raised to {floor:.0} %"
        ));
    }
    Ok(percent.max(floor))
}

fn at_least(duty: f32, floor: f32, notes: &mut Vec<String>) -> u8 {
    if duty < floor {
        notes.push(format!(
            "Speeds below {floor:.0} % were raised to {floor:.0} %"
        ));
    }
    duty.clamp(floor, 100.0).ceil() as u8
}

fn label(control: &Value) -> (String, String) {
    let fan = text(control, "Identifier").unwrap_or_default().to_owned();
    let name = text(control, "NickName")
        .or_else(|| text(control, "Name"))
        .unwrap_or(&fan)
        .to_owned();
    (fan, name)
}

/// Disabled controls are left to the firmware, as in FanControl.
fn enabled(control: &Value) -> bool {
    control["Enable"] == true
}

fn sounds_like_pump(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["pump", "aio"].iter().any(|word| name.contains(word))
}

fn suggested_rpm(control: &Value, id: &str) -> String {
    text(&control["PairedFanSensor"], "Identifier")
        .map_or_else(|| id.replace("/control/", "/fan/"), str::to_owned)
}

fn sources_of(document: &Document, name: &str, depth: u8, out: &mut BTreeSet<String>) {
    let Some(curve) = document.curves.get(name).filter(|_| depth < 8) else {
        return;
    };
    if let Ok(source) = source_of(curve) {
        out.insert(source);
    }
    for child in curve["SelectedFanCurves"].as_array().into_iter().flatten() {
        if let Some(child) = text(child, "Name") {
            sources_of(document, child, depth + 1, out);
        }
    }
    if let Some(target) = text(&curve["SelectedControl"], "Identifier") {
        if let Some(followed) = document
            .controls
            .iter()
            .find(|c| c["Identifier"] == target)
            .and_then(|c| text(&c["SelectedFanCurve"], "Name"))
        {
            sources_of(document, followed, depth + 1, out);
        }
    }
}

/// What the file contains and what of it can be used here.
pub fn preview(input: &str, inventory: &Inventory) -> Result<Preview, String> {
    let document = parse(input)?;
    let none = BTreeMap::new();
    let mut fans = Vec::new();
    for control in document.controls.iter().filter(|c| enabled(c)) {
        let (fan, name) = label(control);
        let mut builder = Builder {
            document: &document,
            inventory,
            temperatures: &none,
            taken: BTreeSet::new(),
            nodes: CurveSet::default(),
        };
        let mut notes = Vec::new();
        let here = inventory.controls.contains_key(&fan);
        let request = builder.request(control, &mut notes);
        let mut sources = BTreeSet::new();
        if let Some(curve) = text(&control["SelectedFanCurve"], "Name") {
            if control["ManualControl"] != true {
                sources_of(&document, curve, 0, &mut sources);
            }
        }
        let problem = if inventory.pumps.contains(&fan) || sounds_like_pump(&name) {
            Some("Looks like a pump; pumps are not imported".into())
        } else if fan.starts_with("/gpu") {
            Some("Graphics card fans are not imported yet".into())
        } else {
            request.as_ref().err().cloned()
        };
        fans.push(Fan {
            mode: request
                .as_ref()
                .ok()
                .filter(|_| problem.is_none())
                .map(|r| match r.mode.as_str() {
                    "curve" => "curve",
                    "composite" => "composite",
                    _ => "manual",
                }),
            curve: request.ok().and_then(|r| r.curve),
            problem,
            notes,
            suggested_control_id: here.then(|| fan.clone()),
            suggested_rpm_id: here.then(|| suggested_rpm(control, &fan)),
            temperatures: sources
                .into_iter()
                .map(|s| {
                    let found = inventory.temperatures.contains_key(&s).then(|| s.clone());
                    (s, found)
                })
                .collect(),
            fan,
            name,
        });
    }
    Ok(Preview {
        fans,
        unknown: document.unknown,
    })
}

/// Converts exactly the fans the user confirmed. `taken` are composite node
/// names already in use.
pub fn convert(
    input: &str,
    confirmations: &[Confirmation],
    temperatures: &BTreeMap<String, String>,
    inventory: &Inventory,
    taken: BTreeSet<String>,
) -> Result<Converted, String> {
    let document = parse(input)?;
    let (mut fans, mut targets) = (BTreeSet::new(), BTreeSet::new());
    for c in confirmations {
        if !fans.insert(&c.fan) || !targets.insert(&c.control_id) {
            return Err("A fan or channel is listed twice".into());
        }
        if !document
            .controls
            .iter()
            .any(|d| enabled(d) && d["Identifier"] == c.fan.as_str())
        {
            return Err(format!("{:?} is not an active fan in this file", c.fan));
        }
    }
    let mut builder = Builder {
        document: &document,
        inventory,
        temperatures,
        taken,
        nodes: CurveSet::default(),
    };
    let (mut assignments, mut skipped, mut all_notes) = (Vec::new(), Vec::new(), Vec::new());
    for control in document.controls.iter().filter(|c| enabled(c)) {
        let (fan, name) = label(control);
        let mut skip = |reason: String| {
            skipped.push(Skipped {
                fan: fan.clone(),
                name: name.clone(),
                reason,
            })
        };
        let Some(c) = confirmations
            .iter()
            .find(|c| c.fan == fan && c.confirmed_fan)
        else {
            skip("Not confirmed".into());
            continue;
        };
        let Some(channel) = inventory.controls.get(&c.control_id) else {
            skip("The chosen channel is not present here".into());
            continue;
        };
        if inventory.pumps.contains(&c.control_id)
            || sounds_like_pump(&name)
            || sounds_like_pump(channel)
        {
            skip("Looks like a pump; pumps are not imported".into());
            continue;
        }
        let mut notes = Vec::new();
        match builder.request(control, &mut notes) {
            Ok(mut request) => {
                request.control_id = c.control_id.clone();
                request.rpm_id = c.rpm_id.clone();
                request.confirmed_fan = true;
                assignments.push(request);
                notes.dedup();
                all_notes.extend(notes.into_iter().map(|n| format!("{name}: {n}")));
            }
            Err(reason) => skip(reason),
        }
    }
    builder.nodes.validate()?;
    Ok(Converted {
        assignments,
        nodes: builder.nodes,
        skipped,
        notes: all_notes,
        unknown: document.unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../tests/fixtures/fancontrol.json");
    const CPU: &str = "/amdcpu/0/temperature/2";
    const BOARD: &str = "/lpc/nct6701d/0/temperature/1";

    fn channel(index: u8) -> String {
        format!("/lpc/nct6701d/0/control/{index}")
    }
    fn inventory() -> Inventory {
        Inventory {
            controls: (0..7)
                .map(|i| (channel(i), format!("Fan #{}", i + 1)))
                .collect(),
            temperatures: [CPU, BOARD]
                .into_iter()
                .map(|id| (id.to_owned(), "mainboard.lhm:/x".to_owned()))
                .collect(),
            pumps: BTreeSet::new(),
        }
    }
    fn confirm(index: u8) -> Confirmation {
        Confirmation {
            fan: channel(index),
            control_id: channel(index),
            rpm_id: format!("/lpc/nct6701d/0/fan/{index}"),
            confirmed_fan: true,
        }
    }
    fn run(confirmations: &[Confirmation]) -> Converted {
        convert(
            EXAMPLE,
            confirmations,
            &BTreeMap::new(),
            &inventory(),
            BTreeSet::from(["fc-1".to_owned()]),
        )
        .unwrap()
    }

    #[test]
    fn preview_shows_every_active_fan_and_what_is_unknown() {
        let preview = preview(EXAMPLE, &inventory()).unwrap();
        let fan = |i: u8| preview.fans.iter().find(|f| f.fan == channel(i)).unwrap();
        assert_eq!(fan(0).mode, Some("curve"));
        assert_eq!(fan(1).mode, Some("manual"));
        assert_eq!(fan(2).mode, Some("composite"));
        assert!(fan(3).problem.as_ref().unwrap().contains("Auto"));
        assert!(fan(4).problem.as_ref().unwrap().contains("pump"));
        assert_eq!(fan(2).temperatures.len(), 2);
        assert!(preview.fans.iter().all(|f| f.fan != channel(6)), "disabled");
        assert!(preview.unknown.iter().any(|u| u.contains("CustomSensors")));
    }

    #[test]
    fn nothing_is_imported_without_a_confirmation_per_fan() {
        let none = run(&[]);
        assert!(none.assignments.is_empty() && none.nodes.nodes.is_empty());
        assert!(none.skipped.iter().all(|s| s.reason == "Not confirmed"));
        let mut unconfirmed = confirm(0);
        unconfirmed.confirmed_fan = false;
        assert!(run(&[unconfirmed]).assignments.is_empty());
        let one = run(&[confirm(1)]);
        assert_eq!(one.assignments.len(), 1);
        assert_eq!(one.assignments[0].control_id, channel(1));
    }

    #[test]
    fn curves_keep_the_floor_and_the_critical_temperature() {
        let result = run(&[confirm(0), confirm(1), confirm(2), confirm(5)]);
        assert_eq!(result.assignments.len(), 4);
        let curve = result.assignments[0].curve.as_ref().unwrap();
        curve.validate().unwrap();
        assert!(curve.points.iter().all(|p| p.duty_percent >= FLOOR));
        assert_eq!(curve.duty(Some(CRITICAL_C), 0), 100.0);
        assert_eq!(curve.duty(None, 0), 100.0);
        // The falling point holds the higher speed.
        assert_eq!(curve.duty(Some(70.0), 0), 70.0);
        assert_eq!(result.assignments[1].duty_percent, Some(40));
        let output = result.assignments[2].composite_output.as_ref().unwrap();
        assert!(result.nodes.nodes.contains_key(output));
        assert!(!result.nodes.nodes.contains_key("fc-1"), "name was taken");
        result.nodes.validate().unwrap();
        for request in &result.assignments {
            request
                .clone()
                .plan(&crate::cooling_sessions::SessionPolicy::legacy())
                .unwrap();
        }
    }

    #[test]
    fn pumps_missing_sensors_and_unknown_things_are_reported() {
        let mut bound = inventory();
        bound.pumps.insert(channel(0));
        bound.temperatures.remove(BOARD);
        let result = convert(
            EXAMPLE,
            &[confirm(0), confirm(2), confirm(3), confirm(4)],
            &BTreeMap::new(),
            &bound,
            BTreeSet::new(),
        )
        .unwrap();
        assert!(result.assignments.is_empty() && result.nodes.nodes.is_empty());
        let reason = |i: u8| {
            let fan = channel(i);
            &result.skipped.iter().find(|s| s.fan == fan).unwrap().reason
        };
        assert!(reason(0).contains("pump"));
        assert!(reason(2).contains("not present"));
        assert!(reason(3).contains("Auto"));
        assert!(reason(4).contains("pump"));
        assert!(parse("{}").is_err());
        assert!(parse("not json").is_err());
    }
}
