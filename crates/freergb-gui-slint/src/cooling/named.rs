//! The user's own list of fans, the same on Windows and Linux: every fan the
//! motherboard reports, the name the user gave it and what controls it now.
//! Only facts from the daemon and pure decisions; `simple` acts on them.

use super::curve::saved;
use super::fans::temperatures;
use crate::i18n::t;
use freergb_control::channels::{
    ChannelBinding, ChannelBindings, ChannelRole, ElectricalMode, LINK_HUB,
};
use freergb_control::{CurveInterpolation, CurvePoint, FanCurve};
use serde_json::{json, Value};

pub const KERNEL: &str = "mainboard.hwmon";
pub const SERVICE: &str = "mainboard.lhm";

/// The ready-made curves: quiet, balanced, strong.
pub const PRESETS: [&str; 3] = [
    "cooling.simple.quiet",
    "cooling.simple.balanced",
    "cooling.simple.strong",
];

/// None of them goes below the 40 % floor every untested fan has.
pub fn preset(index: usize) -> FanCurve {
    let points: [(f32, f32); 4] = match index {
        0 => [(45.0, 40.0), (60.0, 48.0), (75.0, 70.0), (85.0, 100.0)],
        1 => [(40.0, 45.0), (55.0, 58.0), (70.0, 82.0), (80.0, 100.0)],
        _ => [(35.0, 60.0), (50.0, 75.0), (60.0, 90.0), (70.0, 100.0)],
    };
    FanCurve {
        points: points
            .into_iter()
            .map(|(temperature_c, duty_percent)| CurvePoint {
                temperature_c,
                duty_percent,
            })
            .collect(),
        minimum_percent: 40.0,
        critical_c: 85.0,
        // The editor's "calm": short peaks of the processor must not make the
        // fans howl.
        hysteresis_c: 5.0,
        max_rise_percent_per_s: Some(10.0),
        max_fall_percent_per_s: Some(5.0),
        interpolation: CurveInterpolation::Smooth,
    }
}

/// What controls a fan now.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// The BIOS, as without freeRGB.
    Board,
    /// A curve and its temperature sensor.
    Curve(FanCurve, String),
    Fixed(f32),
    /// Something set up on the expert page.
    Other,
}

/// What the user wants to control a fan.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Board,
    /// Without a sensor the current one stays, or the processor counts.
    Curve(FanCurve, Option<String>),
    Full,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fan {
    /// Identity of the control in bindings.
    pub id: String,
    /// Identity of the control for the daemon's fan calls.
    pub native: String,
    pub provider: String,
    pub device: String,
    /// What the chip calls it, for example "Fan #2".
    pub label: String,
    /// Speed sensor: identity in bindings and for fan calls.
    pub tach: Option<(String, String)>,
    /// The turning speed sensor that belongs to this output, if the bindings
    /// name another one. Then `speed` is that of another fan.
    pub right_tach: Option<String>,
    pub speed: Option<f64>,
    pub duty: Option<f64>,
    pub name: Option<String>,
    pub pump: bool,
    pub run: Run,
    /// Linux may still withhold the right to control it.
    pub writable: bool,
    /// Runs at full speed so that the user finds it.
    pub identifying: bool,
    /// Its answer to lower speeds must be tested before the first curve.
    pub needs_test: bool,
    /// Why it does not do what was asked.
    pub fault: String,
}

impl Fan {
    pub fn spinning(&self) -> bool {
        self.speed.is_some_and(|speed| speed > 0.0)
    }
    /// The list for everyday use. A fan that freeRGB controls is never hidden,
    /// not even without a name.
    pub fn listed(&self) -> bool {
        self.name.is_some() || self.run != Run::Board
    }
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.label)
    }
    /// Driver name of the chip: `nct6799` of `mainboard.hwmon:nct6799@…`.
    pub fn chip(&self) -> &str {
        let id = self.device.split_once(':').map_or("", |(_, id)| id);
        id.split('@').next().unwrap_or_default()
    }
    pub fn kernel(&self) -> bool {
        self.provider == KERNEL
    }
    /// Sits on a hub that controls it; freeRGB only shows it.
    pub fn read_only(&self) -> bool {
        self.provider == LINK_HUB
    }
}

/// The daemon's state the list is made of.
pub struct Facts<'a> {
    pub channels: &'a Value,
    pub bindings: &'a ChannelBindings,
    pub hwmon: &'a Value,
    pub background: &'a Value,
    pub sessions: &'a Value,
    pub support: &'a Value,
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn jobs(sessions: &Value) -> impl Iterator<Item = &Value> {
    items(&sessions["jobs"]).chain((!sessions["jobs"].is_array()).then_some(sessions))
}

pub fn running(job: &Value) -> bool {
    matches!(
        text(&job["state"]),
        "authorizing" | "executing" | "stopping"
    )
}

/// Older settings name a control by its sensor instead of the whole identity.
fn same(stored: &str, channel: &Value) -> bool {
    channel["id"] == stored || channel["reading"]["id"] == stored
}

fn curve_of(value: &Value) -> Option<FanCurve> {
    serde_json::from_value(value.clone()).ok()
}

/// State of a fan that the Linux kernel gives access to.
fn kernel_run(view: &Value, id: &str) -> (Run, String) {
    let status = items(&view["status"]).find(|s| s["channel_id"] == id);
    let fault = status
        .filter(|s| s["state"] != "running")
        .map(|s| text(&s["message"]).to_owned())
        .unwrap_or_default();
    let run = match items(&view["assignments"]).find(|a| a["channel_id"] == id) {
        None => Run::Board,
        Some(a) if a["mode"] == "curve" => curve_of(&a["curve"]).map_or(Run::Other, |curve| {
            Run::Curve(curve, text(&a["sensor_id"]).to_owned())
        }),
        Some(a) if a["pump"] == true => Run::Fixed(100.0),
        Some(a) => Run::Fixed(a["percent"].as_f64().unwrap_or(100.0) as f32),
    };
    (run, fault)
}

/// State of a fan behind the protected Windows service.
fn service_run(facts: &Facts, id: &str) -> (Run, String) {
    let entry = |list: &Value| items(list).find(|c| c["control_id"] == id).cloned();
    let live = entry(&facts.background["service"]["channels"]);
    let fault = live
        .as_ref()
        .map(|c| text(&c["fault"]).to_owned())
        .unwrap_or_default();
    let blocked = jobs(facts.sessions).any(|j| j["control_id"] == id && j["state"] == "blocked");
    let fault = if fault.is_empty() && blocked {
        t("cooling.support.heldAt100AfterAWorkerCrash")
    } else {
        fault
    };
    let session = jobs(facts.sessions).any(|job| {
        running(job)
            && job["control_id"] == id
            // Measurements end by themselves.
            && !matches!(text(&job["mode"]), "identify" | "channel_test" | "calibration")
    });
    let run = match entry(&facts.background["saved"]["channels"]) {
        _ if session => Run::Other,
        Some(c) => curve_of(&c["curve"]).map_or(Run::Other, |curve| {
            Run::Curve(curve, text(&c["temperature_id"]).to_owned())
        }),
        None if live.is_some() => Run::Other,
        None => Run::Board,
    };
    (run, fault)
}

/// Every fan output of the motherboard, in the order of the chip, then the fans
/// behind a hub.
pub fn fans(facts: &Facts) -> Vec<Fan> {
    let mut fans = board(facts);
    fans.extend(hub(facts));
    fans
}

fn hub<'a>(facts: &'a Facts) -> impl Iterator<Item = Fan> + 'a {
    items(facts.channels)
        .filter(|c| c["provider"] == LINK_HUB && c["kind"] == "monitor")
        .map(|c| {
            let id = text(&c["id"]);
            let mut bindings = facts.bindings.bindings.iter();
            let bound = bindings.find(|b| b.control_id == id);
            Fan {
                id: id.to_owned(),
                native: id.to_owned(),
                provider: LINK_HUB.to_owned(),
                device: text(&c["device_id"]).to_owned(),
                label: text(&c["name"]).to_owned(),
                tach: None,
                right_tach: None,
                speed: c["reading"]["value"].as_f64(),
                duty: None,
                name: bound
                    .map(|b| b.header.trim().to_owned())
                    .filter(|name| !name.is_empty()),
                pump: bound.is_some_and(|b| b.role == ChannelRole::Pump),
                run: Run::Board,
                writable: false,
                identifying: false,
                needs_test: false,
                fault: String::new(),
            }
        })
}

fn board(facts: &Facts) -> Vec<Fan> {
    let foreign = |channel: &Value| {
        // Graphics cards and the like are no motherboard fans.
        items(&facts.hwmon["chips"]).any(|chip| {
            chip["read_only_hint"] == true
                && text(&channel["id"])
                    .rsplit_once('/')
                    .is_some_and(|(id, _)| chip["id"] == id)
        })
    };
    let speeds: Vec<&Value> = items(facts.channels)
        .filter(|c| c["kind"] == "fan")
        .collect();
    items(facts.channels)
        .filter(|c| c["kind"] == "control" && c["control_available"] == true && !foreign(c))
        .filter_map(|c| {
            let id = text(&c["id"]);
            let native = text(&c["reading"]["id"]);
            let kernel = c["provider"] == KERNEL;
            if !kernel && !(c["provider"] == SERVICE && native.starts_with("/lpc/")) {
                return None;
            }
            let bound = facts
                .bindings
                .bindings
                .iter()
                .find(|b| same(&b.control_id, c));
            let paired = id
                .rsplit_once("/pwm")
                .map(|(chip, index)| format!("{chip}/fan{index}"));
            let own = speeds.iter().find(|fan| {
                if kernel {
                    paired.as_deref().is_some_and(|id| fan["id"] == id)
                } else {
                    fan["device_id"] == c["device_id"] && fan["name"] == c["name"]
                }
            });
            let tach = match bound.and_then(|b| b.tachometer_id.as_deref()) {
                Some(id) => speeds.iter().find(|fan| same(id, fan)),
                None => own,
            };
            // One that shows no speed may have been replaced for a reason.
            let right_tach = own
                .filter(|own| tach.is_none_or(|tach| tach["id"] != own["id"]))
                .filter(|own| own["reading"]["value"].as_f64().is_some_and(|v| v > 0.0))
                .map(|own| text(&own["id"]).to_owned());
            let (run, fault) = if kernel {
                kernel_run(facts.hwmon, id)
            } else {
                service_run(facts, native)
            };
            Some(Fan {
                id: id.to_owned(),
                native: native.to_owned(),
                provider: text(&c["provider"]).to_owned(),
                device: text(&c["device_id"]).to_owned(),
                label: text(&c["name"]).to_owned(),
                tach: tach.map(|fan| {
                    (
                        text(&fan["id"]).to_owned(),
                        text(&fan["reading"]["id"]).to_owned(),
                    )
                }),
                right_tach,
                speed: tach.and_then(|fan| fan["reading"]["value"].as_f64()),
                duty: c["reading"]["value"].as_f64(),
                name: bound
                    .map(|b| b.header.trim().to_owned())
                    .filter(|name| !name.is_empty()),
                pump: bound.is_some_and(|b| b.role == ChannelRole::Pump),
                run,
                writable: !kernel || c["writable"] == true,
                identifying: items(&facts.hwmon["identifying"]).any(|x| x == id)
                    || jobs(facts.sessions).any(|j| {
                        running(j) && j["control_id"] == native && j["mode"] == "identify"
                    }),
                needs_test: !kernel
                    && c["support"]["tier"] == "lhm_supported"
                    && facts.support["channels"][native]["test"] != "passed",
                fault,
            })
        })
        .collect()
}

/// Names the user gave to fans, for their speed and their control sensor:
/// device and sensor identity as in `monitoring.sensors.list`, then the name.
pub fn sensor_names(channels: &Value, bindings: &Value) -> Vec<(String, String, String)> {
    let bindings = serde_json::from_value(bindings["config"].clone()).unwrap_or_default();
    let facts = Facts {
        channels,
        bindings: &bindings,
        hwmon: &Value::Null,
        background: &Value::Null,
        sessions: &Value::Null,
        support: &Value::Null,
    };
    let mut out = Vec::new();
    for fan in fans(&facts) {
        let Some(name) = fan.name else { continue };
        if let Some((id, sensor)) = fan.tach {
            // Usually on the same chip, but the user may choose another one.
            let device = items(channels)
                .find(|c| c["id"] == id.as_str())
                .map_or(fan.device.as_str(), |c| text(&c["device_id"]));
            out.push((device.to_owned(), sensor, name.clone()));
        }
        out.push((fan.device, fan.native, name));
    }
    out
}

/// The processor's temperature. A guess at any other sensor would be worse
/// than none, because the fans follow it.
pub fn processor(hwmon: &Value, sensors: &Value, kernel: bool) -> Option<String> {
    if kernel {
        let chip = |names: &[&str]| {
            let chip = items(&hwmon["chips"]).find(|c| names.contains(&text(&c["name"])))?;
            let temps = || items(&chip["temps"]).filter(|t| t["celsius"].is_number());
            let best = temps()
                .find(|t| {
                    let label = text(&t["label"]);
                    label == "Tctl" || label.starts_with("Package")
                })
                .or_else(|| temps().next())?;
            Some(format!("{}/temp{}", text(&chip["id"]), best["index"]))
        };
        return chip(&["k10temp", "coretemp", "zenpower", "cpu_thermal"]).or_else(|| {
            temperatures(hwmon)
                .into_iter()
                .find(|(_, label)| label.to_lowercase().contains("cpu"))
                .map(|(id, _)| id)
        });
    }
    let board: Vec<(&str, String)> = items(sensors)
        .filter(|s| s["provider"] == SERVICE && s["sensor"]["unit"] == "°C")
        .filter(|s| s["sensor"]["value"].as_f64().is_some_and(|v| v > 0.0))
        .map(|s| {
            (
                text(&s["sensor"]["id"]),
                text(&s["sensor"]["name"]).to_lowercase(),
            )
        })
        .collect();
    let own = |id: &str| id.starts_with("/amdcpu/") || id.starts_with("/intelcpu/");
    board
        .iter()
        .find(|(id, name)| own(id) && (name.contains("tctl") || name.contains("package")))
        .or_else(|| board.iter().find(|(id, _)| own(id)))
        .or_else(|| {
            board
                .iter()
                .find(|(id, name)| id.starts_with("/lpc/") && name.contains("cpu"))
        })
        .map(|(id, _)| (*id).to_owned())
}

/// The call that makes a Linux fan do what the user wants.
pub fn kernel_call(fan: &Fan, want: &Want, cpu: Option<&str>) -> Option<(&'static str, Value)> {
    let id = &fan.native;
    match want {
        Want::Board => Some(("cooling.hwmon.release", json!({ "channel_id": id }))),
        Want::Full => Some((
            "cooling.hwmon.set",
            json!({ "channel_id": id, "mode": "manual", "percent": 100.0, "pump": fan.pump }),
        )),
        Want::Curve(..) if fan.pump => None,
        Want::Curve(curve, sensor) => Some((
            "cooling.hwmon.set",
            json!({ "channel_id": id, "mode": "curve", "curve": curve,
                "sensor_id": sensor_for(fan, sensor.as_deref(), cpu)?, "pump": false }),
        )),
    }
}

fn sensor_for(fan: &Fan, chosen: Option<&str>, cpu: Option<&str>) -> Option<String> {
    let current = match &fan.run {
        Run::Curve(_, sensor) if !sensor.is_empty() => Some(sensor.as_str()),
        _ => None,
    };
    chosen.or(current).or(cpu).map(str::to_owned)
}

/// The complete set for the Windows service after a change to `changed`.
/// `None` if one of them lacks a sensor.
pub fn service_set(
    saved: &Value,
    changed: &[&Fan],
    want: &Want,
    cpu: Option<&str>,
) -> Option<Value> {
    let mut set: Vec<Value> = items(&saved["channels"])
        .filter(|c| !changed.iter().any(|fan| c["control_id"] == *fan.native))
        .cloned()
        .collect();
    if let Want::Curve(curve, sensor) = want {
        for fan in changed.iter().filter(|fan| !fan.pump) {
            set.push(json!({
                "control_id": fan.native,
                "temperature_id": sensor_for(fan, sensor.as_deref(), cpu)?,
                "rpm_id": fan.tach.as_ref()?.1,
                "curve": curve,
                // The user has named it as a fan and seen its speed.
                "confirmed_fan": true,
            }));
        }
    }
    Some(json!({ "channels": set }))
}

/// Which entry of the choice describes a fan: 0 the BIOS, then the presets,
/// then the saved curves.
pub fn choice(run: &Run, curves: &[(String, FanCurve)]) -> Option<usize> {
    match run {
        Run::Board => Some(0),
        Run::Curve(curve, _) => (0..PRESETS.len())
            .find(|i| preset(*i) == *curve)
            .or_else(|| {
                curves
                    .iter()
                    .position(|(_, c)| c == curve)
                    .map(|i| i + PRESETS.len())
            })
            .map(|i| i + 1),
        _ => None,
    }
}

pub fn chosen(index: usize, curves: &[(String, FanCurve)]) -> Option<Want> {
    let index = match index.checked_sub(1) {
        None => return Some(Want::Board),
        Some(index) => index,
    };
    let curve = match index.checked_sub(PRESETS.len()) {
        None => preset(index),
        Some(i) => curves.get(i)?.1.clone(),
    };
    Some(Want::Curve(curve, None))
}

/// `wish`, or `wish 2` and so on if another entry has that name already.
pub fn unique(wish: &str, taken: impl Fn(&str) -> bool) -> String {
    // Names have at most 64 bytes, including the number.
    let mut end = wish.len().min(58);
    while !wish.is_char_boundary(end) {
        end -= 1;
    }
    let wish = wish[..end].trim();
    let mut name = wish.to_owned();
    for number in 2.. {
        if !taken(&name.to_lowercase()) {
            break;
        }
        name = format!("{wish} {number}");
    }
    name
}

/// Which suggested name fits what the board calls a header: the first one is
/// the processor, the fifth the pump.
pub fn fitting(label: &str, pump: &str) -> Option<usize> {
    if sounds_like_pump(label, pump) {
        Some(4)
    } else {
        label.to_lowercase().contains("cpu").then_some(0)
    }
}

/// Whether a name can only mean a pump.
pub fn sounds_like_pump(name: &str, pump: &str) -> bool {
    let name = name.to_lowercase();
    ["pump", "aio", &pump.to_lowercase()]
        .iter()
        .any(|word| !word.is_empty() && name.contains(word))
}

/// The settings with a new name and role for one fan, or without it. The fan
/// also gets its own speed sensor back if the settings named another one.
pub fn rename(config: &mut ChannelBindings, fan: &Fan, name: Option<&str>, pump: bool) {
    let at = config
        .bindings
        .iter()
        .position(|b| b.control_id == fan.id || b.control_id == fan.native);
    let Some(name) = name else {
        if let Some(at) = at {
            config.bindings.remove(at);
        }
        return;
    };
    let role = if pump {
        ChannelRole::Pump
    } else {
        ChannelRole::Fan
    };
    if let Some(at) = at {
        config.bindings[at].header = name.to_owned();
        config.bindings[at].role = role;
        if let Some(tach) = &fan.right_tach {
            // No two entries may have the same one; without an entry each fan
            // gets its own.
            for other in &mut config.bindings {
                if other.tachometer_id.as_ref() == Some(tach) {
                    other.tachometer_id = None;
                }
            }
            config.bindings[at].tachometer_id = Some(tach.clone());
        }
        return;
    }
    // Another fan may have been given this speed sensor by hand.
    let tachometer_id = fan.tach.as_ref().map(|(id, _)| id.clone()).filter(|id| {
        !config
            .bindings
            .iter()
            .any(|b| b.tachometer_id.as_ref() == Some(id))
    });
    config.bindings.push(ChannelBinding {
        provider: fan.provider.clone(),
        device_id: fan.device.clone(),
        control_id: fan.id.clone(),
        tachometer_id,
        header: name.to_owned(),
        role,
        electrical_mode: ElectricalMode::Unknown,
    });
}

/// Saved curves that are not one of the presets under another name.
pub fn own_curves(slice: &Value) -> Vec<(String, FanCurve)> {
    saved(slice)
        .into_iter()
        .filter(|(_, curve)| (0..PRESETS.len()).all(|i| preset(i) != *curve))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(provider: &str, kind: &str, id: &str, name: &str, value: f64) -> Value {
        json!({"provider": provider, "kind": kind, "name": name, "device_id": "board", "id": id,
            "control_available": kind == "control", "writable": true,
            "support": {"tier": "verified"}, "reading": {"id": id, "value": value}})
    }

    struct Rig {
        channels: Value,
        bindings: ChannelBindings,
        hwmon: Value,
        background: Value,
        sessions: Value,
        support: Value,
    }
    impl Rig {
        fn linux() -> Self {
            Self {
                channels: json!([
                    channel(KERNEL, "fan", "nct@x/fan1", "Fan 1", 800.0),
                    channel(KERNEL, "fan", "nct@x/fan2", "Fan 2", 0.0),
                    channel(KERNEL, "control", "nct@x/pwm1", "PWM 1", 40.0),
                    channel(KERNEL, "control", "nct@x/pwm2", "PWM 2", 40.0),
                    channel(KERNEL, "control", "amdgpu@y/pwm1", "PWM 1", 40.0),
                ]),
                bindings: ChannelBindings::default(),
                hwmon: json!({"chips": [
                    {"id": "nct@x", "name": "nct6798", "temps": [
                        {"index": 1, "label": "SYSTIN", "celsius": 30.0},
                        {"index": 2, "label": "CPUTIN", "celsius": 35.0}]},
                    {"id": "amdgpu@y", "name": "amdgpu", "read_only_hint": true},
                    {"id": "k10temp@z", "name": "k10temp", "temps": [
                        {"index": 3, "label": "Tccd1", "celsius": 44.0},
                        {"index": 1, "label": "Tctl", "celsius": 50.0}]}]}),
                background: Value::Null,
                sessions: Value::Null,
                support: Value::Null,
            }
        }
        fn windows() -> Self {
            Self {
                channels: json!([
                    channel(SERVICE, "control", "/lpc/n/0/control/0", "Fan #1", 40.0),
                    channel(SERVICE, "control", "/lpc/n/0/control/1", "Fan #2", 40.0),
                    channel(SERVICE, "fan", "/lpc/n/0/fan/0", "Fan #1", 900.0),
                    channel(SERVICE, "fan", "/lpc/n/0/fan/1", "Fan #2", 700.0),
                    channel(SERVICE, "control", "/gpu-nvidia/0/control/0", "GPU", 40.0),
                ]),
                hwmon: Value::Null,
                ..Self::linux()
            }
        }
        fn fans(&self) -> Vec<Fan> {
            fans(&Facts {
                channels: &self.channels,
                bindings: &self.bindings,
                hwmon: &self.hwmon,
                background: &self.background,
                sessions: &self.sessions,
                support: &self.support,
            })
        }
    }

    #[test]
    fn a_clear_header_name_points_to_a_suggestion() {
        assert_eq!(fitting("CPU Fan", "Pumpe"), Some(0));
        assert_eq!(fitting("CPU Pump", "Pumpe"), Some(4));
        assert_eq!(fitting("Chassis Fan #1", "Pumpe"), None);
    }

    #[test]
    fn motherboard_fans_are_found_with_their_speed_on_both_systems() {
        for rig in [Rig::linux(), Rig::windows()] {
            let fans = rig.fans();
            assert_eq!(fans.len(), 2, "no graphics card");
            assert!(fans[0].spinning());
            assert!(fans.iter().all(|fan| !fan.listed()), "nothing is named yet");
        }
        assert!(!Rig::linux().fans()[1].spinning());
    }

    #[test]
    fn fans_behind_a_hub_can_be_named_but_not_controlled() {
        let mut rig = Rig::windows();
        let list = rig.channels.as_array_mut().unwrap();
        for (id, name, rpm) in [("h/a", "RX fan 1", 1045.0), ("h/b", "AIO pump", 1972.0)] {
            let mut fan = channel(LINK_HUB, "monitor", id, name, rpm);
            fan["writable"] = json!(false);
            list.push(fan);
        }
        let fans = rig.fans();
        assert_eq!(fans.len(), 4, "after those of the motherboard");
        assert!(fans[2].read_only() && fans[2].spinning() && !fans[2].listed());
        assert!(!fans[2].writable && !fans[1].read_only());
        rename(&mut rig.bindings, &fans[2], Some("Vorne"), false);
        rename(&mut rig.bindings, &fans[3], Some("Pumpe"), true);
        rig.bindings.validate().unwrap();
        let fans = rig.fans();
        assert_eq!(fans[2].title(), "Vorne");
        assert!(fans[3].pump && fans[3].listed());
    }

    #[test]
    fn a_controlled_fan_without_a_name_stays_visible() {
        let mut rig = Rig::linux();
        rig.hwmon["assignments"] =
            json!([{"channel_id": "nct@x/pwm2", "mode": "manual", "percent": 55.0}]);
        let fans = rig.fans();
        assert_eq!(fans[1].run, Run::Fixed(55.0));
        assert!(fans[1].listed() && !fans[0].listed());

        let mut rig = Rig::windows();
        rig.sessions = json!({"jobs": [
            {"control_id": "/lpc/n/0/control/0", "mode": "manual", "state": "executing"},
            {"control_id": "/lpc/n/0/control/1", "mode": "identify", "state": "executing"}]});
        let fans = rig.fans();
        assert_eq!(fans[0].run, Run::Other);
        assert!(fans[1].identifying && !fans[1].listed(), "ends by itself");
    }

    #[test]
    fn a_name_belongs_to_both_sensors_of_a_fan() {
        for mut rig in [Rig::linux(), Rig::windows()] {
            assert!(sensor_names(&rig.channels, &Value::Null).is_empty());
            let fan = rig.fans()[0].clone();
            rename(&mut rig.bindings, &fan, Some("Vorne"), false);
            let names = sensor_names(&rig.channels, &json!({ "config": rig.bindings }));
            let ids: Vec<&str> = names.iter().map(|(_, id, _)| id.as_str()).collect();
            assert_eq!(ids, [fan.tach.unwrap().1, fan.native]);
            assert!(names.iter().all(|(d, _, n)| d == "board" && n == "Vorne"));
        }
    }

    #[test]
    fn a_name_can_be_given_changed_and_taken_away() {
        let mut rig = Rig::linux();
        let fan = rig.fans()[0].clone();
        rename(&mut rig.bindings, &fan, Some("Vorne"), false);
        rig.bindings.validate().unwrap();
        assert_eq!(rig.fans()[0].title(), "Vorne");
        rename(&mut rig.bindings, &fan, Some("Pumpe"), true);
        assert_eq!(rig.bindings.bindings.len(), 1);
        assert!(rig.fans()[0].pump);
        rename(&mut rig.bindings, &fan, None, false);
        assert!(!rig.fans()[0].listed());
    }

    #[test]
    fn a_new_name_brings_the_right_speed_sensor_back() {
        let mut rig = Rig::windows();
        let fans = rig.fans();
        assert!(fans.iter().all(|fan| fan.right_tach.is_none()));
        rename(&mut rig.bindings, &fans[0], Some("Pumpe"), true);
        rename(&mut rig.bindings, &fans[1], Some("Vorne"), false);
        // Both the wrong way round, as only the expert page allows it.
        rig.bindings.bindings[0].tachometer_id = Some("/lpc/n/0/fan/1".into());
        rig.bindings.bindings[1].tachometer_id = Some("/lpc/n/0/fan/0".into());
        let fan = rig.fans()[1].clone();
        assert_eq!(fan.speed, Some(900.0), "that of the pump");
        rename(&mut rig.bindings, &fan, Some("Hinten"), false);
        rig.bindings.validate().unwrap();
        let fans = rig.fans();
        assert_eq!((fans[0].speed, fans[1].speed), (Some(900.0), Some(700.0)));
        assert!(fans.iter().all(|fan| fan.right_tach.is_none()));

        // A dead sensor may have been replaced on purpose.
        let mut rig = Rig::linux();
        let fan = rig.fans()[1].clone();
        rename(&mut rig.bindings, &fan, Some("Vorne"), false);
        rig.bindings.bindings[0].tachometer_id = Some("nct@x/fan1".into());
        assert_eq!(rig.fans()[1].right_tach, None);
    }

    #[test]
    fn only_a_turning_fan_without_a_name_asks_for_one() {
        let mut rig = Rig::linux();
        let ask = |rig: &Rig| {
            let bindings = json!({ "config": rig.bindings });
            super::super::unnamed_fan(&rig.channels, &bindings, &rig.hwmon)
        };
        assert!(ask(&rig));
        let fan = rig.fans()[0].clone();
        rename(&mut rig.bindings, &fan, Some("Vorne"), false);
        assert!(!ask(&rig), "the other header stands still");
        rig.channels = json!([]);
        rig.bindings = ChannelBindings::default();
        assert!(!ask(&rig));
    }

    #[test]
    fn names_stay_unique_and_short_enough() {
        let taken = |name: &str| ["vorne", "vorne 2"].contains(&name);
        assert_eq!(unique("Vorne", taken), "Vorne 3");
        assert_eq!(unique("Hinten", taken), "Hinten");
        assert!(unique(&"ü".repeat(60), |_| false).len() <= 64);
        assert!(sounds_like_pump("AIO_PUMP", "Pumpe") && !sounds_like_pump("Hinten", "Pumpe"));
    }

    #[test]
    fn fans_follow_the_processor_and_keep_a_chosen_sensor() {
        let rig = Rig::linux();
        let cpu = processor(&rig.hwmon, &Value::Null, true);
        assert_eq!(cpu.as_deref(), Some("k10temp@z/temp1"));
        let mut fan = rig.fans()[0].clone();
        let want = Want::Curve(preset(0), None);
        let sensor =
            |fan: &Fan| kernel_call(fan, &want, cpu.as_deref()).unwrap().1["sensor_id"].clone();
        assert_eq!(sensor(&fan), "k10temp@z/temp1");
        fan.run = Run::Curve(preset(1), "nct@x/temp1".into());
        assert_eq!(sensor(&fan), "nct@x/temp1");
        fan.run = Run::Board;
        assert!(kernel_call(&fan, &want, None).is_none(), "never a guess");

        let sensors = json!([
            {"provider": SERVICE, "sensor": {"id": "/lpc/n/0/temperature/0", "name": "System", "unit": "°C", "value": 30.0}},
            {"provider": SERVICE, "sensor": {"id": "/amdcpu/0/temperature/2", "name": "Core (Tctl/Tdie)", "unit": "°C", "value": 50.0}}]);
        assert_eq!(
            processor(&Value::Null, &sensors, false).as_deref(),
            Some("/amdcpu/0/temperature/2")
        );
        assert_eq!(processor(&Value::Null, &json!([sensors[0]]), false), None);
    }

    #[test]
    fn a_pump_never_gets_a_curve() {
        let mut fan = Rig::linux().fans()[0].clone();
        fan.pump = true;
        let want = Want::Curve(preset(0), None);
        assert!(kernel_call(&fan, &want, Some("t")).is_none());
        let (_, full) = kernel_call(&fan, &Want::Full, None).unwrap();
        assert_eq!(
            (&full["percent"], &full["pump"]),
            (&json!(100.0), &json!(true))
        );
        let set = service_set(&json!({"channels": []}), &[&fan], &want, Some("t")).unwrap();
        assert_eq!(set["channels"], json!([]));
    }

    #[test]
    fn the_windows_set_keeps_the_other_fans() {
        let fans = Rig::windows().fans();
        let saved = json!({"channels": [
            {"control_id": "/lpc/n/0/control/0", "curve": 1},
            {"control_id": "/lpc/n/0/control/1", "curve": 2}]});
        let want = Want::Curve(preset(1), None);
        let set = service_set(&saved, &[&fans[0]], &want, Some("cpu")).unwrap();
        let set = set["channels"].as_array().unwrap();
        assert_eq!((set.len(), &set[0]["curve"]), (2, &json!(2)));
        assert_eq!(set[1]["rpm_id"], "/lpc/n/0/fan/0");
        let left = service_set(&saved, &[&fans[0]], &Want::Board, None).unwrap();
        assert_eq!(left["channels"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn presets_are_valid_safe_and_recognised() {
        let own = vec![("Mine".to_owned(), FanCurve::default())];
        for i in 0..PRESETS.len() {
            let curve = preset(i);
            curve.validate().unwrap();
            assert!(curve.minimum_percent >= 40.0 && curve.critical_c <= 85.0);
            // As the daemon returns it.
            let back = curve_of(&json!(curve)).unwrap();
            assert_eq!(choice(&Run::Curve(back, String::new()), &own), Some(i + 1));
            assert_eq!(chosen(i + 1, &own), Some(Want::Curve(curve, None)));
        }
        let mine = Run::Curve(FanCurve::default(), String::new());
        assert_eq!(choice(&mine, &own), Some(4));
        assert_eq!(choice(&Run::Board, &own), Some(0));
        assert_eq!(choice(&Run::Fixed(50.0), &own), None);
        assert_eq!(chosen(9, &own), None);
    }
}
