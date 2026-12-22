//! Local warnings while the window is open: the same rules, file
//! (`sensor-alerts.json`) and behaviour as the egui client. Never changes
//! hardware and is no cooling fail-safe.

use crate::i18n::t;
use crate::prefs::config_root;
use crate::sensors::Sensor;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;

const FILE: &str = "sensor-alerts.json";
const MAX_BYTES: u64 = 128 * 1024;
pub const MAX_RULES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub device: String,
    pub sensor: String,
    pub unit: String,
    pub minimum: f64,
    pub maximum: f64,
    pub hysteresis: f64,
}

pub fn validate(rules: &[Rule]) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(t("monitoring.alerts.tooMany"));
    }
    let mut keys = std::collections::BTreeSet::new();
    for r in rules {
        if r.device.is_empty()
            || r.sensor.is_empty()
            || r.device.len() > 512
            || r.sensor.len() > 512
            || r.unit.len() > 32
            || !r.minimum.is_finite()
            || !r.maximum.is_finite()
            || !r.hysteresis.is_finite()
            || r.minimum >= r.maximum
            || r.hysteresis < 0.0
            || r.hysteresis > (r.maximum - r.minimum) / 2.0
            || !keys.insert((&r.device, &r.sensor))
        {
            return Err(t("monitoring.alerts.invalid"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Healthy,
    Missing,
    Low,
    High,
}
impl Condition {
    pub fn label(self) -> String {
        t(match self {
            Self::Healthy => "monitoring.alerts.healthy",
            Self::Missing => "monitoring.alerts.missing",
            Self::Low => "monitoring.alerts.low",
            Self::High => "monitoring.alerts.high",
        })
    }
}

#[derive(Default)]
pub struct State {
    pub active: Option<Condition>,
    pending: Option<(Condition, f64)>,
    pub acknowledged: bool,
}
impl State {
    fn observe(&mut self, rule: &Rule, value: Option<f64>, now: f64) {
        let condition = match value.filter(|v| v.is_finite()) {
            None => Condition::Missing,
            Some(v)
                if v < rule.minimum
                    || (self.active == Some(Condition::Low)
                        && v < rule.minimum + rule.hysteresis) =>
            {
                Condition::Low
            }
            Some(v)
                if v > rule.maximum
                    || (self.active == Some(Condition::High)
                        && v > rule.maximum - rule.hysteresis) =>
            {
                Condition::High
            }
            Some(_) => Condition::Healthy,
        };
        if self.active == Some(condition) {
            self.pending = None;
            return;
        }
        match self.pending {
            Some((candidate, since)) if candidate == condition && now - since >= 3.0 => {
                self.active = Some(condition);
                self.pending = None;
                self.acknowledged = false;
            }
            Some((candidate, _)) if candidate == condition => {}
            _ => self.pending = Some((condition, now)),
        }
    }
}

impl State {
    pub fn warns(&self) -> bool {
        self.active.is_some_and(|c| c != Condition::Healthy) && !self.acknowledged
    }
}

pub fn read() -> Result<Vec<Rule>, String> {
    let Some(path) = config_root().map(|p| p.join(FILE)) else {
        return Ok(Vec::new());
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut text = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_BYTES {
        return Err(t("monitoring.alerts.tooMany"));
    }
    let rules: Vec<Rule> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    validate(&rules)?;
    Ok(rules)
}

pub fn write(rules: &[Rule]) -> Result<(), String> {
    validate(rules)?;
    let root = config_root().ok_or("Configuration directory unavailable")?;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let path = root.join(FILE);
    let temporary = path.with_extension("json.tmp");
    let text = serde_json::to_vec_pretty(rules).map_err(|e| e.to_string())?;
    std::fs::write(&temporary, text).map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct Alerts {
    pub rules: Vec<Rule>,
    states: BTreeMap<(String, String), State>,
}

fn key(rule: &Rule) -> (String, String) {
    (rule.device.clone(), rule.sensor.clone())
}

impl Alerts {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self {
            rules,
            states: BTreeMap::new(),
        }
    }
    /// Checks every rule; without a live connection every reading is missing.
    pub fn observe(&mut self, sensors: &[Sensor], live: bool, now: f64) {
        for rule in &self.rules {
            if validate(std::slice::from_ref(rule)).is_err() {
                self.states.remove(&key(rule));
                continue;
            }
            let value = sensors
                .iter()
                .find(|s| s.from_device && s.device_id == rule.device && s.id == rule.sensor)
                .filter(|s| live && s.unit == rule.unit)
                .and_then(Sensor::fresh_value);
            self.states
                .entry(key(rule))
                .or_default()
                .observe(rule, value, now);
        }
    }
    pub fn unacknowledged(&self) -> usize {
        self.states.values().filter(|s| s.warns()).count()
    }
    pub fn state(&self, rule: &Rule) -> Option<&State> {
        self.states.get(&key(rule))
    }
    /// Adds a rule for the sensor if it has none and there is room.
    pub fn add(&mut self, sensor: &Sensor) -> bool {
        let known = self
            .rules
            .iter()
            .any(|r| r.device == sensor.device_id && r.sensor == sensor.id);
        if known || self.rules.len() >= MAX_RULES || !sensor.from_device {
            return false;
        }
        self.rules.push(Rule {
            device: sensor.device_id.clone(),
            sensor: sensor.id.clone(),
            unit: sensor.unit.clone(),
            minimum: 0.0,
            maximum: 10000.0,
            hysteresis: 0.0,
        });
        true
    }
    /// Changed limits start a new observation.
    pub fn edit(&mut self, index: usize, change: impl FnOnce(&mut Rule)) {
        if let Some(rule) = self.rules.get_mut(index) {
            change(rule);
            self.states.remove(&key(rule));
        }
    }
    pub fn remove(&mut self, index: usize) {
        if index < self.rules.len() {
            let rule = self.rules.remove(index);
            self.states.remove(&key(&rule));
        }
    }
    pub fn acknowledge(&mut self, index: usize) {
        if let Some(state) = self
            .rules
            .get(index)
            .and_then(|r| self.states.get_mut(&key(r)))
        {
            state.acknowledged = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brief_excursions_do_not_accumulate_and_high_recovery_has_hysteresis() {
        let r = rule();
        let mut s = State::default();
        s.observe(&r, Some(1200.0), 0.0);
        s.observe(&r, Some(1200.0), 3.0);
        s.observe(&r, Some(2100.0), 4.0);
        s.observe(&r, Some(1200.0), 6.0);
        s.observe(&r, Some(2100.0), 7.0);
        s.observe(&r, Some(2100.0), 9.0);
        assert_eq!(s.active, Some(Condition::Healthy));
        s.observe(&r, Some(2100.0), 10.0);
        assert_eq!(s.active, Some(Condition::High));
        s.acknowledged = true;
        s.observe(&r, Some(1950.0), 11.0);
        s.observe(&r, Some(1950.0), 20.0);
        assert_eq!(s.active, Some(Condition::High));
        s.observe(&r, Some(1900.0), 21.0);
        s.observe(&r, Some(1900.0), 24.0);
        assert_eq!(s.active, Some(Condition::Healthy));
        s.observe(&r, Some(2100.0), 25.0);
        s.observe(&r, Some(2100.0), 28.0);
        assert_eq!(s.active, Some(Condition::High));
        assert!(!s.acknowledged);
    }
    fn rule() -> Rule {
        Rule {
            device: "d".into(),
            sensor: "s".into(),
            unit: "rpm".into(),
            minimum: 500.0,
            maximum: 2000.0,
            hysteresis: 100.0,
        }
    }
    #[test]
    fn debounce_hysteresis_and_acknowledgement_reset() {
        let r = rule();
        let mut s = State::default();
        s.observe(&r, Some(400.0), 0.0);
        s.observe(&r, Some(400.0), 2.9);
        assert_eq!(s.active, None);
        s.observe(&r, Some(400.0), 3.0);
        assert_eq!(s.active, Some(Condition::Low));
        s.acknowledged = true;
        s.observe(&r, Some(550.0), 4.0);
        assert_eq!(s.active, Some(Condition::Low));
        assert!(s.acknowledged);
        s.observe(&r, Some(600.0), 5.0);
        s.observe(&r, Some(600.0), 8.0);
        assert_eq!(s.active, Some(Condition::Healthy));
        s.observe(&r, None, 9.0);
        s.observe(&r, None, 12.0);
        assert_eq!(s.active, Some(Condition::Missing));
        assert!(!s.acknowledged);
    }
    #[test]
    fn invalid_rules_are_rejected() {
        let r = rule();
        assert!(validate(std::slice::from_ref(&r)).is_ok());
        assert!(validate(&[r.clone(), r]).is_err());
        for (min, max, h) in [
            (f64::NAN, 2000.0, 0.0),
            (500.0, 400.0, 0.0),
            (500.0, 2000.0, 800.0),
            (500.0, 2000.0, -1.0),
        ] {
            let mut r = rule();
            r.minimum = min;
            r.maximum = max;
            r.hysteresis = h;
            assert!(validate(&[r]).is_err());
        }
    }
    #[test]
    fn stale_disconnected_and_changed_units_cannot_look_healthy() {
        let mut a = Alerts::new(vec![rule()]);
        let sensor = |age_ms: u64, unit: &str| Sensor {
            device_id: "d".into(),
            device: "D".into(),
            id: "s".into(),
            name: "S".into(),
            unit: unit.into(),
            value: Some(1200.0),
            age_ms,
            from_device: true,
        };
        a.observe(&[sensor(0, "rpm")], true, 0.0);
        a.observe(&[sensor(0, "rpm")], true, 3.0);
        assert_eq!(a.unacknowledged(), 0);
        a.observe(&[sensor(3001, "rpm")], true, 4.0);
        a.observe(&[sensor(0, "C")], true, 7.0);
        a.observe(&[sensor(0, "rpm")], false, 8.0);
        assert_eq!(a.unacknowledged(), 1);
        a.acknowledge(0);
        assert_eq!(a.unacknowledged(), 0);
        a.edit(0, |r| r.minimum = 1.0);
        assert!(a.state(&a.rules[0]).is_none());
        assert!(!a.add(&sensor(0, "rpm")), "one rule per sensor");
        a.remove(0);
        assert!(a.add(&sensor(0, "rpm")));
    }
}
