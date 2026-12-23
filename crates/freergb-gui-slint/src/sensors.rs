//! Sensor readings of devices and cooling providers in one list.

use freergb_control::sensors::MAX_AGE_MS;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    pub device_id: String,
    pub device: String,
    pub id: String,
    pub name: String,
    pub unit: String,
    pub value: Option<f64>,
    pub age_ms: u64,
    /// Read from `devices.list`; warning rules only cover these.
    pub from_device: bool,
}

impl Sensor {
    /// Older readings must never look live.
    pub fn stale(&self) -> bool {
        self.age_ms > MAX_AGE_MS
    }
    pub fn fresh_value(&self) -> Option<f64> {
        self.value.filter(|v| v.is_finite() && !self.stale())
    }
    pub fn is_temperature(&self) -> bool {
        matches!(self.unit.as_str(), "°C" | "C")
    }
    pub fn key(&self) -> String {
        format!("{}\n{}", self.device_id, self.id)
    }
}

fn read(sensor: &Value, device_id: &str, device: &str, connected: bool) -> Option<Sensor> {
    let text = |key: &str| sensor[key].as_str().unwrap_or_default().to_owned();
    let id = sensor["id"].as_str()?.to_owned();
    let name = text("name");
    Some(Sensor {
        device_id: device_id.to_owned(),
        device: device.to_owned(),
        name: if name.is_empty() { id.clone() } else { name },
        id,
        unit: text("unit"),
        value: sensor["value"].as_f64(),
        // A reading without an age, or of a lost device, counts as stale.
        age_ms: sensor["age_ms"]
            .as_u64()
            .filter(|_| connected)
            .unwrap_or(u64::MAX),
        from_device: false,
    })
}

/// `devices.list` sensors, then those only `monitoring.sensors.list` reports.
pub fn collect(devices: &Value, monitoring: &Value) -> Vec<Sensor> {
    let mut out = Vec::new();
    for device in devices.as_array().into_iter().flatten() {
        let id = device["info"]["id"].as_str().unwrap_or_default();
        let name = device["info"]["name"].as_str().unwrap_or(id);
        let connected = device["status"] == "Connected";
        for sensor in device["sensors"].as_array().into_iter().flatten() {
            out.extend(read(sensor, id, name, connected).map(|s| Sensor {
                from_device: true,
                ..s
            }));
        }
    }
    for entry in monitoring.as_array().into_iter().flatten() {
        let id = entry["device_id"].as_str().unwrap_or_default();
        let name = entry["device_name"].as_str().unwrap_or(id);
        let Some(sensor) = read(&entry["sensor"], id, name, true) else {
            continue;
        };
        if !out
            .iter()
            .any(|s| s.device_id == sensor.device_id && s.id == sensor.id)
        {
            out.push(sensor);
        }
    }
    out
}

/// Whole numbers for speeds and percent, one decimal for everything else.
pub fn number(value: f64, unit: &str) -> String {
    if unit.eq_ignore_ascii_case("rpm") || unit == "%" {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

/// One spelling for a unit that drivers write in several ways.
pub fn unit(unit: &str) -> &str {
    if unit.eq_ignore_ascii_case("rpm") {
        "RPM"
    } else {
        unit
    }
}

/// Short form for lists, such as `1180 RPM`.
pub fn with_unit(value: f64, name: &str) -> String {
    format!("{value:.0} {}", unit(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_every_sensor_once_and_marks_old_readings() {
        let devices = json!([
            {"info": {"id": "a", "name": "Hub"}, "status": "Connected", "sensors": [
                {"id": "t", "name": "CPU", "unit": "°C", "value": 40.0, "age_ms": 3000},
                {"id": "r", "name": "Fan", "unit": "RPM", "value": 900, "age_ms": 3001}]},
            {"info": {"id": "b", "name": "Gone"}, "status": "Disconnected", "sensors": [
                {"id": "t", "unit": "°C", "value": 40.0, "age_ms": 0}]}]);
        let monitoring = json!([
            {"provider": "devices", "device_id": "a", "device_name": "Hub", "sensor": {"id": "t", "value": 1.0, "age_ms": 0}},
            {"provider": "mainboard.lhm", "device_id": "m", "device_name": "Board", "sensor": {"id": "x", "name": "VRM", "unit": "°C", "value": 50.0, "age_ms": 0}}]);
        let all = collect(&devices, &monitoring);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].fresh_value(), Some(40.0));
        assert_eq!(all[1].fresh_value(), None);
        assert!(all[1].stale() && all[1].unit == "RPM");
        assert_eq!(all[2].fresh_value(), None, "lost devices are never fresh");
        assert!(!all[3].from_device && all[3].is_temperature());
    }
}
