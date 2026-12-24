//! Fan-curve editor: geometry, editing rules and the saved curves. The rules
//! for moving and inserting points live on `FanCurve` and are shared with the
//! egui client.

use super::{ask, connected, fans, locked, Ask, Shared, State};
use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::models::{index_of, keep_list, set_model};
use crate::sensors::Sensor;
use crate::ui::{Cooling, CurvePointRow, SavedCurve};
use freergb_control::{CurveInterpolation, FanCurve};
use serde_json::{json, Value};
use slint::ComponentHandle;
use std::cmp::Ordering;

const T_MAX: f32 = 110.0;
/// Pointer distance (px) at which a point counts as picked.
const PICK_RADIUS: f32 = 24.0;

/// Plot area in pixels with its temperature range.
#[derive(Clone, Copy)]
pub struct Plot {
    pub t_min: f32,
    pub w: f32,
    pub h: f32,
}
impl Plot {
    fn x(&self, t: f32) -> f32 {
        ((t - self.t_min) / (T_MAX - self.t_min)).clamp(0.0, 1.0) * self.w
    }
    fn y(&self, duty: f32) -> f32 {
        (1.0 - (duty / 100.0).clamp(0.0, 1.0)) * self.h
    }
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let t = self.t_min + (x / self.w.max(1.0)).clamp(0.0, 1.0) * (T_MAX - self.t_min);
        let duty = (1.0 - (y / self.h.max(1.0)).clamp(0.0, 1.0)) * 100.0;
        (t.round(), duty.round())
    }
    fn pick(&self, curve: &FanCurve, x: f32, y: f32) -> Option<usize> {
        curve
            .points
            .iter()
            .map(|p| (self.x(p.temperature_c) - x).hypot(self.y(p.duty_percent) - y))
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, distance)| *distance <= PICK_RADIUS)
            .map(|(index, _)| index)
    }
}

/// Negative temperatures are rare, so the axis starts at 0 unless needed.
pub fn t_min(curve: &FanCurve) -> f32 {
    if curve.points.iter().any(|p| p.temperature_c < 0.0) {
        -20.0
    } else {
        0.0
    }
}

/// The axis must not change under the pointer while a point is dragged.
fn axis(state: &State) -> f32 {
    state
        .drag
        .as_ref()
        .map_or_else(|| t_min(&state.curve), |drag| drag.t_min)
}

/// A point held by the pointer.
pub struct Drag {
    index: usize,
    t_min: f32,
    /// From the pointer to the point (px), so that grabbing never moves it.
    offset: (f32, f32),
    /// The curve as it was picked up; points that were pushed return to it.
    from: FanCurve,
}
impl Drag {
    fn new(curve: &FanCurve, plot: Plot, index: usize, x: f32, y: f32) -> Self {
        let point = &curve.points[index];
        Self {
            index,
            t_min: plot.t_min,
            offset: (
                plot.x(point.temperature_c) - x,
                plot.y(point.duty_percent) - y,
            ),
            from: curve.clone(),
        }
    }

    /// The curve with the held point under the pointer. The neighbours limit
    /// the temperature, but not the duty: it may never fall with rising
    /// temperature, so points in the way go along instead of blocking.
    fn curve(&self, plot: Plot, x: f32, y: f32) -> FanCurve {
        let mut curve = self.from.clone();
        let (t, duty) = plot.at(x + self.offset.0, y + self.offset.1);
        let duty = duty.clamp(curve.minimum_percent, 100.0);
        let points = &mut curve.points;
        let low = match self.index {
            0 => -20.0,
            i => points[i - 1].temperature_c + 1.0,
        };
        let high = points
            .get(self.index + 1)
            .map_or(curve.critical_c.min(T_MAX), |p| p.temperature_c - 1.0);
        if low <= high {
            points[self.index].temperature_c = t.clamp(low, high);
        }
        for (i, point) in points.iter_mut().enumerate() {
            point.duty_percent = match i.cmp(&self.index) {
                Ordering::Less => point.duty_percent.min(duty),
                Ordering::Equal => duty,
                Ordering::Greater => point.duty_percent.max(duty),
            };
        }
        curve
    }
}

/// SVG path of the duty over temperature; `closed` fills down to the axis.
fn path(curve: &FanCurve, plot: Plot, closed: bool) -> String {
    let (Some(first), Some(last)) = (curve.points.first(), curve.points.last()) else {
        return String::new();
    };
    let mut nodes = vec![(0.0, plot.y(first.duty_percent))];
    for pair in curve.points.windows(2) {
        nodes.push((plot.x(pair[0].temperature_c), plot.y(pair[0].duty_percent)));
        match curve.interpolation {
            CurveInterpolation::Step => {
                nodes.push((plot.x(pair[1].temperature_c), plot.y(pair[0].duty_percent)));
            }
            // Drawn from the same calculation the service runs.
            CurveInterpolation::Smooth => {
                let (from, to) = (pair[0].temperature_c, pair[1].temperature_c);
                let steps = ((plot.x(to) - plot.x(from)) / 3.0).ceil().max(1.0) as usize;
                nodes.extend((1..steps).map(|i| {
                    let t = from + (to - from) * i as f32 / steps as f32;
                    (plot.x(t), plot.y(curve.duty(Some(t), 0)))
                }));
            }
            CurveInterpolation::Linear => {}
        }
    }
    let critical = plot.x(curve.critical_c);
    nodes.push((plot.x(last.temperature_c), plot.y(last.duty_percent)));
    nodes.push((critical, plot.y(last.duty_percent)));
    if closed {
        nodes.extend([(critical, plot.h), (0.0, plot.h)]);
    } else {
        // From the emergency temperature on, the fan runs at 100 %.
        nodes.extend([(critical, 0.0), (plot.w, 0.0)]);
    }
    let mut out = String::new();
    for (i, (x, y)) in nodes.iter().enumerate() {
        out += &format!("{}{x:.1} {y:.1} ", if i == 0 { "M" } else { "L" });
    }
    if closed {
        out.push('Z');
    }
    out
}

/// Accepts a decimal comma and a trailing unit.
pub fn parse_number(text: &str) -> Option<f32> {
    let text = text.trim().replace(',', ".").replace('−', "-");
    text.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.')
        .parse()
        .ok()
        .filter(|v: &f32| v.is_finite())
}

pub fn short(value: f32) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// Raises the minimum and every point below it, so the curve stays valid.
fn set_minimum(curve: &mut FanCurve, minimum: f32) {
    curve.minimum_percent = minimum.clamp(0.0, 100.0);
    for point in &mut curve.points {
        point.duty_percent = point.duty_percent.max(curve.minimum_percent);
    }
}

/// Inserts a point; a place without room leaves the curve unchanged.
fn insert(curve: &mut FanCurve, temperature: f32, duty: f32) -> Option<usize> {
    let mut next = curve.clone();
    let index = next.insert_curve_point(temperature, duty)?;
    if curve.validate().is_ok() && next.validate().is_err() {
        return None;
    }
    *curve = next;
    Some(index)
}

fn remove(curve: &mut FanCurve, index: usize) -> bool {
    let possible = curve.points.len() > 2 && index < curve.points.len();
    if possible {
        curve.points.remove(index);
    }
    possible
}

/// Daemon and curve errors in the user's language where we have the text.
pub fn explain(error: &str) -> String {
    let key = [
        ("curve needs 2..64 points", "validation.curvePointCount"),
        ("invalid cooling limits", "validation.criticalTemperature"),
        ("invalid curve point", "validation.pointDuty"),
        ("temperatures must increase", "validation.monotonicCurve"),
        (
            "extends beyond critical temperature",
            "validation.curveCriticalLimit",
        ),
        ("step limits must be", "validation.rateLimit"),
        ("constant must be", "validation.duty"),
        ("trigger needs 0 <=", "validation.triggerDuty"),
        ("trigger needs idle", "validation.triggerTemperature"),
        ("mix needs 1..16", "validation.mixSources"),
        ("equilibrium needs 20", "validation.equilibriumTemperature"),
        ("equilibrium needs 0", "validation.equilibriumDuty"),
        ("equilibrium gain", "validation.equilibriumResponse"),
        ("curve cycle", "validation.curveCycle"),
        ("Invalid provider, channel", "cooling.expert.headerName"),
        ("Duplicate control or header", "cooling.expert.headerName"),
    ]
    .into_iter()
    .find(|(part, _)| error.contains(part))
    .map(|(_, key)| key);
    let Some(key) = key else {
        return error.to_owned();
    };
    // Graph errors start with the name of the node they are about.
    match error.split_once(": ") {
        Some((name, _)) if !name.contains(' ') => format!("{name}: {}", t(key)),
        _ => t(key),
    }
}

/// `cooling.curves.list` as typed curves; broken entries are left out.
pub fn saved(slice: &Value) -> Vec<(String, FanCurve)> {
    slice
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, curve)| {
            Some((name.clone(), serde_json::from_value(curve.clone()).ok()?))
        })
        .collect()
}

/// Why a new curve cannot be stored under this name.
fn name_problem(name: &str, existing: &[(String, FanCurve)]) -> Option<String> {
    existing
        .iter()
        .any(|(n, _)| n == name.trim())
        .then(|| t("cooling.curvesSection.aCurveWithThisNameExists"))
}

fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control)
}

/// Live reading of the chosen sensor and what the curve makes of it.
fn marker(state: &State, sensors: &[Sensor]) -> (Option<f32>, String) {
    let Some(sensor) = sensors.iter().find(|s| s.key() == state.source) else {
        return (None, String::new());
    };
    let value = sensor.fresh_value().map(|v| v as f32);
    // Missing and stale readings request full speed, exactly like the daemon.
    let duty = state.curve.duty(value, 0).round();
    let text = match value {
        Some(v) => format!("{v:.0} °C → {duty} %"),
        None => format!("{} → {duty} %", t("monitoring.unavailable")),
    };
    (value, text)
}

/// Hysteresis and step limits (up, down; 0 = none) behind the simple choice of
/// how fans follow the curve. The emergency temperature ignores all of them.
const RESPONSES: [(f32, f32, f32); 3] = [(5.0, 10.0, 5.0), (2.0, 0.0, 0.0), (0.0, 0.0, 0.0)];

fn response(curve: &FanCurve) -> Option<usize> {
    let now = (
        curve.hysteresis_c,
        curve.max_rise_percent_per_s.unwrap_or(0.0),
        curve.max_fall_percent_per_s.unwrap_or(0.0),
    );
    RESPONSES.iter().position(|r| *r == now)
}

fn set_response(curve: &mut FanCurve, index: usize) {
    if let Some(&(hysteresis, rise, fall)) = RESPONSES.get(index) {
        curve.hysteresis_c = hysteresis;
        curve.max_rise_percent_per_s = (rise > 0.0).then_some(rise);
        curve.max_fall_percent_per_s = (fall > 0.0).then_some(fall);
    }
}

/// Temperature of a new point when the pointer is on the line, away from the
/// existing points.
fn free_spot(curve: &FanCurve, plot: Plot, x: f32, y: f32) -> Option<f32> {
    if !(0.0..=plot.w).contains(&x) || plot.pick(curve, x, y).is_some() {
        return None;
    }
    let (temperature, _) = plot.at(x, y);
    let duty = curve.duty(Some(temperature), 0);
    if temperature >= curve.critical_c || (plot.y(duty) - y).abs() > PICK_RADIUS {
        return None;
    }
    insert(&mut curve.clone(), temperature, duty.round()).map(|_| temperature)
}

pub fn show(ctx: &Ctx, state: &mut State) {
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    let curves = saved(&ctx.slice("curves"));
    // Follow changes made elsewhere as long as nothing was edited here.
    if let (Some(name), None) = (&state.name, &state.saving) {
        match curves.iter().find(|(n, _)| n == name) {
            Some((_, curve)) if state.curve == state.base && *curve != state.base => {
                state.curve = curve.clone();
                state.base = curve.clone();
            }
            Some((_, curve)) if state.curve == *curve => state.base = curve.clone(),
            Some(_) => {}
            // Deleted elsewhere: keep the edits as a new curve.
            None if ctx.slice("curves").is_object() => {
                state.new_name = state.name.take().unwrap_or_default();
            }
            None => {}
        }
    }
    let curve = &state.curve;
    if state.selected.is_some_and(|i| i >= curve.points.len()) {
        state.selected = None;
    }
    let points = curve
        .points
        .iter()
        .map(|p| CurvePointRow {
            temperature: p.temperature_c,
            duty: p.duty_percent,
            label: format!(
                "{} °C · {} %",
                short(p.temperature_c),
                short(p.duty_percent)
            )
            .into(),
        })
        .collect();
    set_model(&g.get_points(), points, |m| g.set_points(m));
    state.revision = state.revision.wrapping_add(1);
    g.set_revision(state.revision);
    g.set_t_min(axis(state));
    g.set_selected(state.selected.map_or(-1, |i| i as i32));
    g.set_focus_tick(state.focus_tick);
    let last = curve.points.last().map_or(40.0, |p| p.temperature_c);
    g.set_critical_floor(last.ceil().max(40.0));
    g.set_minimum(curve.minimum_percent);
    g.set_critical(curve.critical_c);
    g.set_hysteresis(curve.hysteresis_c);
    g.set_rise(curve.max_rise_percent_per_s.unwrap_or(0.0));
    g.set_fall(curve.max_fall_percent_per_s.unwrap_or(0.0));
    let picked = state.selected.and_then(|i| curve.points.get(i));
    g.set_can_remove(picked.is_some() && curve.points.len() > 2);
    g.set_response(response(curve).map_or(-1, |i| i as i32));

    let unnamed = state.name.is_none();
    g.set_curve_ok(connected(ctx) && ctx.slice("curves").is_object() && curve.validate().is_ok());
    let problem = curve.validate().err().map(|e| explain(&e)).or_else(|| {
        (unnamed && state.fan.is_none())
            .then(|| name_problem(&state.new_name, &curves))
            .flatten()
    });
    let changed = state.curve != state.base;
    g.set_unnamed(unnamed);
    g.set_unsaved(changed);
    g.set_name(state.new_name.clone().into());
    g.set_title(
        match (&state.name, state.new_name.trim()) {
            (Some(name), _) => name.clone(),
            (None, "") => t("cooling.curvesSection.untitledCurve"),
            (None, name) => name.to_owned(),
        }
        .into(),
    );
    g.set_can_save(
        connected(ctx)
            && ctx.slice("curves").is_object()
            && problem.is_none()
            && if unnamed {
                valid_name(&state.new_name)
            } else {
                changed
            },
    );
    g.set_problem(problem.unwrap_or_default().into());
    let rows = curves
        .iter()
        .map(|(name, curve)| SavedCurve {
            name: name.as_str().into(),
            detail: format!(
                "{}–{} % · {} °C",
                short(curve.points.first().map_or(0.0, |p| p.duty_percent)),
                short(curve.points.last().map_or(0.0, |p| p.duty_percent)),
                short(curve.critical_c)
            )
            .into(),
            active: state.name.as_ref() == Some(name),
        })
        .collect();
    set_model(&g.get_saved(), rows, |m| g.set_saved(m));
    let names: Vec<String> = curves.iter().map(|(name, _)| name.clone()).collect();
    g.set_saved_index(state.name.as_ref().map_or(-1, |n| index_of(&names, n)));
    g.set_saved_names(keep_list(Some(g.get_saved_names()), names));

    let temperatures = offered(state);
    let names = temperatures
        .iter()
        .map(|s| {
            if s.device.is_empty() {
                s.name.clone()
            } else {
                format!("{} · {}", s.name, s.device)
            }
        })
        .collect();
    let position = |key: &str| temperatures.iter().position(|s| s.key() == key);
    // Until the user picks a sensor (or when it is gone): the processor.
    let source = position(&state.source)
        .or_else(|| {
            temperatures
                .iter()
                .position(|s| s.name.to_lowercase().contains("cpu"))
        })
        .or((!temperatures.is_empty()).then_some(0));
    state.source = source.map_or(String::new(), |i| temperatures[i].key());
    g.set_sources(keep_list(Some(g.get_sources()), names));
    g.set_source(source.map_or(-1, |i| i as i32));
    let (temperature, text) = marker(state, &state.sensors);
    g.set_marker_known(temperature.is_some());
    g.set_marker_temperature(temperature.unwrap_or_default());
    g.set_marker_duty(state.curve.duty(temperature, 0));
    g.set_marker_text(text.into());
}

/// New curves are rounded.
pub fn new_curve() -> FanCurve {
    FanCurve {
        interpolation: CurveInterpolation::Smooth,
        ..FanCurve::default()
    }
}

/// Older curves have straight lines. They keep running that way until the user
/// moves a point; then the picture turns round, and saving applies it.
fn round_off(curve: &mut FanCurve) {
    if curve.interpolation == CurveInterpolation::Linear {
        curve.interpolation = CurveInterpolation::Smooth;
    }
}

/// Temperatures the curve can follow. For one fan only those its controller
/// can read, otherwise all, because they just move the marker.
pub fn offered(state: &State) -> Vec<&Sensor> {
    state
        .sensors
        .iter()
        .filter(|s| s.is_temperature())
        .filter(|s| match &state.fan {
            None => true,
            Some(fan) if fan.kernel() => s.device_id.starts_with(super::named::KERNEL),
            Some(_) => {
                s.device_id.starts_with(super::named::SERVICE)
                    && ["/lpc/", "/amdcpu/", "/intelcpu/", "/gpu-"]
                        .iter()
                        .any(|kind| s.id.starts_with(kind))
            }
        })
        .collect()
}

/// Loads a saved curve, or the default one as a new curve.
pub fn open(ctx: &Ctx, state: &mut State, name: Option<String>) {
    let curves = saved(&ctx.slice("curves"));
    let found = name.and_then(|n| curves.into_iter().find(|(name, _)| *name == n));
    let (name, curve) = found.map_or((None, new_curve()), |(n, c)| (Some(n), c));
    state.name = name;
    state.new_name.clear();
    state.base = curve.clone();
    state.curve = curve;
    state.selected = None;
    state.drag = None;
}

fn save(ctx: &Ctx, shared: &Shared) {
    let (name, curve, before) = {
        let s = shared.borrow();
        let name = s
            .name
            .clone()
            .unwrap_or_else(|| s.new_name.trim().to_owned());
        (name, s.curve.clone(), s.base.clone())
    };
    if !valid_name(&name) || curve.validate().is_err() {
        return;
    }
    let shared = shared.clone();
    ctx.call(
        "cooling.curves.save",
        json!({ "name": name, "curve": curve }),
        move |ctx, reply| match reply {
            Ok(_) => {
                ctx.ui().global::<Cooling>().set_naming(false);
                ctx.toast(&tf(
                    "cooling.curvesSection.curveValueSaved",
                    &[("p0", &name)],
                ));
                let mut s = shared.borrow_mut();
                // Show it as saved now, not only after the next poll.
                if s.curve == curve {
                    s.base = curve.clone();
                    s.saving = Some(name);
                }
                let view = ctx.slice("hwmon");
                let ids = if curve == before || locked(ctx) {
                    Vec::new()
                } else {
                    fans::followers(&view, &before)
                };
                if !ids.is_empty() {
                    let names: Vec<_> = ids.iter().map(|id| fans::header_name(&view, id)).collect();
                    ask(
                        ctx,
                        &mut s,
                        Ask::Follow(ids, curve),
                        t("cooling.curve.followTitle"),
                        tf("cooling.curve.followText", &[("fans", &names.join(", "))]),
                        t("cooling.hwmonSection.apply"),
                    );
                }
            }
            Err(error) => ctx.fail(&error),
        },
    );
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    let s = shared.clone();
    g.on_curve_line(move |w, h, _| {
        let s = s.borrow();
        let t_min = axis(&s);
        path(&s.curve, Plot { t_min, w, h }, false).into()
    });
    let s = shared.clone();
    g.on_curve_area(move |w, h, _| {
        let s = s.borrow();
        let t_min = axis(&s);
        path(&s.curve, Plot { t_min, w, h }, true).into()
    });

    let s = shared.clone();
    g.on_free_spot(move |x, y, w, h, _| {
        let s = s.borrow();
        let t_min = axis(&s);
        free_spot(&s.curve, Plot { t_min, w, h }, x, y).unwrap_or(-1000.0)
    });
    let s = shared.clone();
    g.on_duty_at(move |t, _| s.borrow().curve.duty(Some(t), 0));

    // Every edit: change the draft, then show it.
    let edit = |change: Box<dyn Fn(&mut State)>| {
        let (c, s) = (ctx.clone(), shared.clone());
        move || {
            let mut s = s.borrow_mut();
            change(&mut s);
            show(&c, &mut s);
        }
    };
    let pointer = |change: fn(&mut State, Plot, f32, f32)| {
        let (c, s) = (ctx.clone(), shared.clone());
        move |x, y, w, h| {
            let mut s = s.borrow_mut();
            let t_min = axis(&s);
            change(&mut s, Plot { t_min, w, h }, x, y);
            show(&c, &mut s);
        }
    };
    g.on_pointer_down(pointer(|s, plot, x, y| {
        let index = plot.pick(&s.curve, x, y).or_else(|| {
            // On the line: a new point that can be dragged right away.
            let temperature = free_spot(&s.curve, plot, x, y)?;
            let duty = s.curve.duty(Some(temperature), 0).round();
            let index = insert(&mut s.curve, temperature, duty)?;
            round_off(&mut s.curve);
            Some(index)
        });
        s.selected = index;
        s.drag = index.map(|i| Drag::new(&s.curve, plot, i, x, y));
        s.focus_tick += 1;
    }));
    g.on_pointer_move(pointer(|s, plot, x, y| {
        let Some(drag) = &s.drag else { return };
        let next = drag.curve(plot, x, y);
        if next.points != s.curve.points {
            s.curve = next;
            round_off(&mut s.curve);
        }
    }));
    g.on_add_at(pointer(|s, plot, x, y| {
        if plot.pick(&s.curve, x, y).is_none() {
            let (temperature, duty) = plot.at(x, y);
            if let Some(index) = insert(&mut s.curve, temperature, duty) {
                round_off(&mut s.curve);
                s.selected = Some(index);
                s.focus_tick += 1;
            }
        }
        s.drag = None;
    }));
    g.on_remove_at(pointer(|s, plot, x, y| {
        if let Some(index) = plot.pick(&s.curve, x, y) {
            if remove(&mut s.curve, index) {
                s.selected = None;
            }
        }
        s.drag = None;
    }));
    g.on_pointer_up(edit(Box::new(|s| s.drag = None)));
    let s = shared.clone();
    g.on_point_at(move |x, y, w, h, _| {
        let s = s.borrow();
        let plot = Plot {
            t_min: axis(&s),
            w,
            h,
        };
        plot.pick(&s.curve, x, y).map_or(-1, |i| i as i32)
    });
    g.on_remove_point(edit(Box::new(|s| {
        if s.selected.is_some_and(|i| remove(&mut s.curve, i)) {
            s.selected = None;
        }
    })));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_select_point(move |index| {
        let mut s = s.borrow_mut();
        s.selected = usize::try_from(index).ok();
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_nudge(move |index, dt, dd| {
        let mut s = s.borrow_mut();
        let index = index as usize;
        s.selected = Some(index);
        if let Some(p) = s.curve.points.get(index).cloned() {
            let (temperature, duty) = (p.temperature_c + dt, p.duty_percent + dd);
            if s.curve.clamp_moved_point(index, temperature, duty) {
                round_off(&mut s.curve);
            }
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_limit(move |key, v| {
        let mut s = s.borrow_mut();
        let curve = &mut s.curve;
        let rate = (v >= 1.0).then_some(v.min(100.0));
        match key.as_str() {
            "minimum" => set_minimum(curve, v),
            "critical" => {
                let last = curve.points.last().map_or(40.0, |p| p.temperature_c);
                curve.critical_c = v.clamp(last.max(40.0), T_MAX);
            }
            "hysteresis" => curve.hysteresis_c = v.clamp(0.0, 10.0),
            "rise" => curve.max_rise_percent_per_s = rate,
            _ => curve.max_fall_percent_per_s = rate,
        }
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_source(move |index| {
        let mut s = s.borrow_mut();
        s.source = offered(&s)
            .get(index.max(0) as usize)
            .map(|sensor| sensor.key())
            .unwrap_or_default();
        show(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_response(move |index| {
        let mut s = s.borrow_mut();
        set_response(&mut s.curve, index as usize);
        show(&c, &mut s);
    });
    g.on_revert_curve(edit(Box::new(|s| {
        s.curve = s.base.clone();
        s.selected = None;
    })));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_name(move |name| {
        let mut s = s.borrow_mut();
        s.new_name = name.into();
        show(&c, &mut s);
    });
    let switch = |ctx: &Ctx, shared: &Shared, name: Option<String>| {
        let mut s = shared.borrow_mut();
        if s.curve != s.base {
            // Never drop edits without asking.
            ask(
                ctx,
                &mut s,
                Ask::Open(name),
                t("cooling.channelBindings.discardEdits"),
                t("cooling.curve.discard"),
                t("cooling.channelBindings.discardEdits"),
            );
        } else {
            open(ctx, &mut s, name);
            show(ctx, &mut s);
        }
    };
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_open_curve(move |name| switch(&c, &s, Some(name.into())));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_new_curve(move || switch(&c, &s, None));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_save_curve(move || {
        if s.borrow().fan.is_some() {
            super::simple::save_curve(&c, &s.borrow(), &s);
        } else {
            save(&c, &s);
        }
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_delete_curve(move || {
        let mut s = s.borrow_mut();
        if let Some(name) = s.name.clone() {
            let title = tf("cooling.curvesSection.deleteValue", &[("p0", &name)]);
            ask(
                &c,
                &mut s,
                Ask::DeleteCurve(name),
                t("common.deleteConfirm"),
                title.clone(),
                title,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: Plot = Plot {
        t_min: 0.0,
        w: 1100.0,
        h: 200.0,
    };

    #[test]
    fn points_are_picked_near_the_pointer_and_moved_inside_the_limits() {
        let mut curve = FanCurve::default();
        assert_eq!(PLOT.pick(&curve, 255.0, 135.0), Some(0));
        assert_eq!(PLOT.pick(&curve, 380.0, 20.0), None);
        let (t, d) = PLOT.at(2000.0, -50.0);
        assert_eq!((t, d), (110.0, 100.0));
        curve.clamp_moved_point(2, t, d);
        assert_eq!(curve.points[2].temperature_c, curve.critical_c);
        curve.validate().unwrap();
    }

    #[test]
    fn a_dragged_point_follows_the_pointer_and_takes_its_neighbours_along() {
        let curve = FanCurve::default();
        let duties =
            |c: &FanCurve| -> Vec<f32> { c.points.iter().map(|p| p.duty_percent).collect() };
        // Picked up beside its centre: nothing moves yet.
        let (x, y) = (PLOT.x(50.0) + 15.0, PLOT.y(55.0) - 9.0);
        assert_eq!(PLOT.pick(&curve, x, y), Some(1));
        let drag = Drag::new(&curve, PLOT, 1, x, y);
        assert_eq!(drag.curve(PLOT, x, y).points, curve.points);
        // 10 degrees to the right, 10 % up.
        let moved = drag.curve(PLOT, x + 100.0, y - 20.0);
        assert_eq!(moved.points[1].temperature_c, 60.0);
        assert_eq!(duties(&moved), [30.0, 65.0, 100.0]);
        // Below the point before it and back again.
        let low = drag.curve(PLOT, x, y + 56.0);
        low.validate().unwrap();
        assert_eq!(duties(&low), [27.0, 27.0, 100.0]);
        assert_eq!(drag.curve(PLOT, x, y).points, curve.points);
        // The first point lifts the ones it passes; the last one stays put in
        // temperature and nothing goes below the minimum.
        let drag = Drag::new(&curve, PLOT, 0, PLOT.x(25.0), PLOT.y(30.0));
        let high = drag.curve(PLOT, 2000.0, PLOT.y(80.0));
        high.validate().unwrap();
        assert_eq!(duties(&high), [80.0, 80.0, 100.0]);
        assert_eq!(high.points[0].temperature_c, 49.0);
        let floor = drag.curve(PLOT, 0.0, 900.0);
        floor.validate().unwrap();
        assert_eq!(floor.points[0].duty_percent, curve.minimum_percent);
    }

    /// Middle of the widest gap, the first place where another point helps.
    fn widest_gap(curve: &FanCurve) -> Option<(f32, f32)> {
        let pair = curve.points.windows(2).max_by(|a, b| {
            let gap = |p: &[freergb_control::CurvePoint]| p[1].temperature_c - p[0].temperature_c;
            gap(a).total_cmp(&gap(b))
        })?;
        Some((
            (pair[0].temperature_c + pair[1].temperature_c) / 2.0,
            (pair[0].duty_percent + pair[1].duty_percent) / 2.0,
        ))
    }

    #[test]
    fn inserting_and_removing_never_breaks_a_curve() {
        let mut curve = FanCurve::default();
        curve.clamp_moved_point(2, 200.0, 100.0);
        assert_eq!(insert(&mut curve, 100.0, 100.0), None, "no room there");
        assert_eq!(curve.points.len(), 3);
        for _ in 0..200 {
            if let Some((t, d)) = widest_gap(&curve) {
                insert(&mut curve, t.round(), d.round());
            }
            curve.validate().unwrap();
        }
        while remove(&mut curve, 0) {
            curve.validate().unwrap();
        }
        assert_eq!(curve.points.len(), 2);
    }

    #[test]
    fn raising_the_minimum_lifts_the_points() {
        let mut curve = FanCurve::default();
        set_minimum(&mut curve, 60.0);
        curve.validate().unwrap();
        assert_eq!(curve.points[0].duty_percent, 60.0);
    }

    #[test]
    fn the_line_jumps_to_full_speed_at_the_emergency_temperature() {
        let line = path(&FanCurve::default(), PLOT, false);
        assert!(line.starts_with("M0.0 140.0 L250.0 140.0 "), "{line}");
        assert!(line.ends_with("L850.0 0.0 L1100.0 0.0 "), "{line}");
        assert!(path(&FanCurve::default(), PLOT, true).ends_with('Z'));
    }

    #[test]
    fn the_drawn_line_is_what_the_service_runs() {
        let curve = new_curve();
        for node in path(&curve, PLOT, false)
            .split_whitespace()
            .collect::<Vec<_>>()
            .chunks(2)
        {
            let x: f32 = node[0][1..].parse().unwrap();
            let y: f32 = node[1].parse().unwrap();
            if x < 850.0 {
                let duty = curve.duty(Some(x / 10.0), 0);
                assert!((PLOT.y(duty) - y).abs() < 0.3, "{x} {y} {duty}");
            }
        }
    }

    #[test]
    fn numbers_accept_a_comma_and_a_unit() {
        assert_eq!(parse_number(" 45,5 °C"), Some(45.5));
        assert_eq!(parse_number("−5"), Some(-5.0));
        assert_eq!(parse_number("50%"), Some(50.0));
        assert_eq!(parse_number("warm"), None);
        assert_eq!(parse_number("NaN"), None);
    }

    #[test]
    fn names_must_be_new_and_errors_are_translated() {
        let existing = vec![("Quiet".to_owned(), FanCurve::default())];
        assert!(name_problem(" Quiet ", &existing).is_some());
        assert!(name_problem("Loud", &existing).is_none());
        assert!(!valid_name("  ") && !valid_name("a\nb") && valid_name("Leise"));
        let error = explain("curve_1: constant must be 0..100 percent");
        assert!(
            error.starts_with("curve_1: ") && !error.contains("constant"),
            "{error}"
        );
        assert_eq!(explain("something else"), "something else");
    }

    #[test]
    fn a_stale_live_reading_shows_full_speed() {
        let devices = json!([{"info": {"id": "a", "name": "Hub"}, "status": "Connected", "sensors": [
            {"id": "t", "name": "CPU", "unit": "°C", "value": 40.0, "age_ms": 9000}]}]);
        let sensors = crate::sensors::collect(&devices, &Value::Null);
        let state = State {
            source: sensors[0].key(),
            ..State::default()
        };
        let (value, text) = marker(&state, &sensors);
        assert_eq!(value, None);
        assert!(text.contains("100 %"), "{text}");
        assert_eq!(marker(&state, &[]), (None, String::new()));
    }

    #[test]
    fn a_click_on_the_line_adds_a_point_but_not_elsewhere() {
        let curve = FanCurve::default();
        // 40 °C is 45 % on the default curve.
        assert_eq!(free_spot(&curve, PLOT, 400.0, 110.0), Some(40.0));
        assert_eq!(free_spot(&curve, PLOT, 400.0, 20.0), None, "off the line");
        assert_eq!(free_spot(&curve, PLOT, 500.0, 90.0), None, "on a point");
        assert_eq!(free_spot(&curve, PLOT, 1000.0, 0.0), None, "emergency zone");
    }

    #[test]
    fn response_choices_are_valid_and_recognised() {
        let mut curve = FanCurve::default();
        assert_eq!(response(&curve), Some(1));
        for i in 0..RESPONSES.len() {
            set_response(&mut curve, i);
            curve.validate().unwrap();
            assert_eq!(response(&curve), Some(i));
        }
        curve.hysteresis_c = 7.0;
        assert_eq!(response(&curve), None);
    }
}
