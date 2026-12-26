//! Quiet mode in the daemon: one shared switch that every control loop asks
//! before it writes a duty. The rules are in `freergb_control::quiet`, the
//! safety concept in docs/COOLING_SAFETY.md ("Quiet mode").
//!
//! The engine checks temperatures, time and fans once a second. The state is
//! never saved, so a restarted daemon always begins with the normal curves.
use crate::composite_feed::CompositeFeed;
use freergb_control::fan_support::SAFE_FAN_FLOOR;
use freergb_control::quiet::{
    curve_limit, limit_for, quiet_duty, refusal, QuietRun, Reason, Watched, DURATION_MS,
};
use freergb_control::sensor_sources::classify;
use freergb_control::FanCurve;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Slow motherboard readers need several seconds for one round.
const MAX_READING_AGE_MS: u64 = 10_000;

/// The fans quiet mode may slow down, and what they depend on.
#[derive(Clone, Debug, Default)]
pub struct Fans {
    pub count: usize,
    /// `(sensor id, critical temperature)` of their curves.
    pub sensors: Vec<(String, f32)>,
    /// Composite curve outputs they follow.
    pub outputs: Vec<String>,
    /// Changes with every assignment, pause and fault of any fan.
    pub key: String,
}

impl Fans {
    pub fn add(&mut self, other: Fans) {
        self.count += other.count;
        self.sensors.extend(other.sensors);
        self.outputs.extend(other.outputs);
        self.key += &other.key;
        self.key.push('\n');
    }
}

/// Whether a curve ever asks for more than quiet mode allows.
pub fn can_slow(curve: &FanCurve) -> bool {
    let lowest = curve.minimum_percent.max(f32::from(SAFE_FAN_FLOOR));
    curve.points.iter().any(|p| p.duty_percent > lowest)
}

struct Inner {
    epoch: Instant,
    #[cfg(test)]
    skew_ms: u64,
    run: Option<QuietRun>,
    /// When and why the last run ended.
    ended: Option<(u64, Reason)>,
    /// Result of the last engine check, for the next start.
    seen: Option<(u64, Snapshot)>,
}

#[derive(Clone, Debug)]
struct Snapshot {
    fans: Fans,
    readings: Vec<Watched>,
    /// A curve sensor or composite output without a value.
    missing: Option<String>,
}

impl Snapshot {
    fn refusal(&self) -> Option<Reason> {
        refusal(self.fans.count, &self.readings).or_else(|| {
            self.missing.as_ref().map(|sensor| Reason::SensorLost {
                sensor: sensor.clone(),
            })
        })
    }
}

/// Shared handle. The default one is switched off.
#[derive(Clone)]
pub struct Quiet(Arc<Mutex<Inner>>);

impl Default for Quiet {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Inner {
            epoch: Instant::now(),
            #[cfg(test)]
            skew_ms: 0,
            run: None,
            ended: None,
            seen: None,
        })))
    }
}

impl Inner {
    fn now_ms(&self) -> u64 {
        let now = self.epoch.elapsed().as_millis() as u64;
        #[cfg(test)]
        let now = now + self.skew_ms;
        now
    }
    fn end(&mut self, reason: Reason) {
        if self.run.take().is_some() {
            tracing::info!(?reason, "quiet mode ended");
            self.ended = Some((self.now_ms(), reason));
        }
    }
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `nct6798 temp1` instead of a sysfs path; other ids stay as they are.
fn short_name(id: &str) -> String {
    match (id.split_once('@'), id.rsplit_once('/')) {
        (Some((chip, _)), Some((_, input))) => format!("{chip} {input}"),
        _ => id.to_owned(),
    }
}

/// The temperatures that count, from the engine's device and sensor list.
fn snapshot(devices: &Value, feed: &CompositeFeed, fans: Fans) -> Snapshot {
    let mut readings = Vec::new();
    for device in devices.as_array().into_iter().flatten() {
        if device["status"] != "Connected" {
            continue;
        }
        let device_id = device["info"]["id"].as_str().unwrap_or_default();
        let provider = device["provider"].as_str().unwrap_or("device");
        for sensor in device["sensors"].as_array().into_iter().flatten() {
            let id = sensor["id"].as_str().unwrap_or_default();
            let name = sensor["name"].as_str().unwrap_or_default();
            let (Some(celsius), Some("°C" | "C")) =
                (sensor["value"].as_f64(), sensor["unit"].as_str())
            else {
                continue;
            };
            if sensor["age_ms"]
                .as_u64()
                .is_none_or(|age| age > MAX_READING_AGE_MS)
            {
                continue;
            }
            let own = fans
                .sensors
                .iter()
                .filter(|(sensor, _)| sensor == id)
                .map(|(_, critical)| curve_limit(*critical));
            let general = limit_for(classify(provider, device_id, name), device_id, name)
                .filter(|_| !crate::engine::is_temperature_limit(name));
            let Some(limit_c) = own.chain(general).reduce(f32::min) else {
                continue;
            };
            let device_name = device["info"]["name"].as_str().unwrap_or_default();
            readings.push(Watched {
                id: format!("{device_id}|{id}"),
                name: format!("{device_name} {name}").trim().to_owned(),
                celsius: celsius as f32,
                limit_c,
            });
        }
    }
    let lost_sensor = fans.sensors.iter().find(|(id, _)| {
        !readings
            .iter()
            .any(|r| r.id.split_once('|').is_some_and(|(_, s)| s == id))
    });
    let missing = lost_sensor.map(|(id, _)| short_name(id)).or_else(|| {
        fans.outputs
            .iter()
            .find(|output| !feed.trusted(output, Instant::now()))
            .cloned()
    });
    Snapshot {
        fans,
        readings,
        missing,
    }
}

impl Quiet {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine's check, once a second.
    pub fn check(&self, devices: &Value, feed: &CompositeFeed, fans: Fans) {
        self.check_at(wall_ms(), devices, feed, fans);
    }

    fn check_at(&self, wall_ms: u64, devices: &Value, feed: &CompositeFeed, fans: Fans) {
        let seen = snapshot(devices, feed, fans);
        let mut inner = self.lock();
        let now = inner.now_ms();
        if let Some(run) = &mut inner.run {
            let end = run
                .check(now, wall_ms, &seen.readings, &seen.fans.key)
                .or_else(|| {
                    seen.missing.as_ref().map(|sensor| Reason::SensorLost {
                        sensor: sensor.clone(),
                    })
                });
            if let Some(reason) = end {
                inner.end(reason);
            }
        }
        inner.seen = Some((now, seen));
    }

    /// Starts the hour, or starts it again. `key` describes the fans right now.
    pub fn start(&self, key: &str) -> Result<(), Reason> {
        let mut inner = self.lock();
        let now = inner.now_ms();
        let seen = match &inner.seen {
            Some((at, seen)) if now - at <= freergb_control::quiet::MAX_CHECK_AGE_MS => {
                seen.clone()
            }
            _ => return Err(Reason::Interrupted),
        };
        if let Some(reason) = seen.refusal() {
            return Err(reason);
        }
        if seen.fans.key != key {
            // Changed within the last second: these fans were not checked yet.
            return Err(Reason::FansChanged);
        }
        inner.run = Some(QuietRun::new(now, wall_ms(), &seen.readings, seen.fans.key));
        inner.ended = None;
        tracing::info!(fans = seen.fans.count, "quiet mode started");
        Ok(())
    }

    pub fn stop(&self) {
        self.lock().end(Reason::Stopped);
    }

    /// The protected service did not take part: its fans keep their speed.
    pub fn service_refused(&self) {
        self.lock().end(Reason::ServiceRefused);
    }

    /// The hour is running and the temperatures are being checked.
    pub fn holds(&self) -> bool {
        let inner = self.lock();
        inner
            .run
            .as_ref()
            .is_some_and(|run| run.holds(inner.now_ms()))
    }

    /// The duty to use for a request; unchanged unless quiet mode holds.
    pub fn duty(&self, requested: f32, minimum_percent: f32) -> f32 {
        let inner = self.lock();
        match &inner.run {
            Some(run) if run.holds(inner.now_ms()) => quiet_duty(requested, minimum_percent),
            _ => requested,
        }
    }

    /// `cooling.quiet.get`.
    pub fn view(&self) -> Value {
        let inner = self.lock();
        let now = inner.now_ms();
        let remaining = inner.run.as_ref().map_or(0, |run| run.remaining_ms(now));
        let refusal = match &inner.seen {
            Some((_, seen)) => seen.refusal(),
            None => Some(Reason::NoFans),
        };
        json!({
            "active": remaining > 0,
            "holding": inner.run.as_ref().is_some_and(|run| run.holds(now)),
            "remaining_s": remaining.div_ceil(1000),
            "duration_s": DURATION_MS / 1000,
            "fans": inner.seen.as_ref().map_or(0, |(_, seen)| seen.fans.count),
            "refusal": refusal,
            "ended": inner.ended.as_ref().map(|(_, reason)| reason),
            "ended_ago_s": inner.ended.as_ref().map(|(at, _)| now.saturating_sub(*at) / 1000),
        })
    }
}

/// One line for logs and API errors; the GUI translates the reason itself.
pub fn describe(reason: &Reason) -> String {
    match reason {
        Reason::TimeOver => "Quiet mode is over".into(),
        Reason::Stopped => "Quiet mode was switched off".into(),
        Reason::TooWarm {
            sensor,
            celsius,
            limit_c,
        } => format!("Too warm for quiet mode: {sensor} {celsius:.0} °C (limit {limit_c:.0} °C)"),
        Reason::SensorLost { sensor } => format!("No reading from {sensor}"),
        Reason::FansChanged => "The fan settings just changed; try again".into(),
        Reason::Interrupted => "Temperatures are not being checked right now".into(),
        Reason::ServiceRefused => "The background fan service did not accept quiet mode".into(),
        Reason::NoFans => "freeRGB controls no fan that quiet mode may slow down".into(),
        Reason::NoTemperature => "No temperature sensor to watch".into(),
    }
}

#[cfg(test)]
impl Quiet {
    /// Quiet mode that has just started.
    pub fn running() -> Self {
        let quiet = Self::default();
        let watched = Watched {
            id: "x|cpu".into(),
            name: "CPU".into(),
            celsius: 50.0,
            limit_c: 80.0,
        };
        quiet.lock().run = Some(QuietRun::new(0, wall_ms(), &[watched], String::new()));
        quiet
    }

    /// Moves the monotonic clock forward.
    pub fn advance(&self, ms: u64) {
        self.lock().skew_ms += ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices(cpu: Option<f64>) -> Value {
        json!([
            {"status":"Connected","provider":"mainboard.hwmon",
             "info":{"id":"mainboard.hwmon:k10temp@x","name":"k10temp"},
             "sensors":[{"id":"k10temp@x/temp1","name":"Tctl","unit":"°C","value":cpu,"age_ms":0}]},
            {"status":"Connected","provider":"mainboard.hwmon",
             "info":{"id":"mainboard.hwmon:nct6798@x","name":"nct6798"},
             "sensors":[
                {"id":"nct6798@x/temp1","name":"SYSTIN","unit":"°C","value":40.0,"age_ms":0},
                // An unconnected input; no curve uses it.
                {"id":"nct6798@x/temp7","name":"AUXTIN3","unit":"°C","value":127.0,"age_ms":0}]}
        ])
    }
    fn fans() -> Fans {
        Fans {
            count: 1,
            sensors: vec![("nct6798@x/temp1".into(), 60.0)],
            outputs: Vec::new(),
            key: "a".into(),
        }
    }
    fn started() -> Quiet {
        let quiet = Quiet::default();
        quiet.check(&devices(Some(50.0)), &CompositeFeed::default(), fans());
        quiet.start("a").unwrap();
        assert_eq!(quiet.duty(80.0, 0.0), 40.0);
        quiet
    }
    fn ended(quiet: &Quiet) -> Value {
        assert_eq!(quiet.duty(80.0, 0.0), 80.0);
        assert_eq!(quiet.view()["active"], false);
        quiet.view()["ended"]["reason"].clone()
    }

    #[test]
    fn heat_and_a_lost_sensor_give_the_fans_back() {
        let feed = CompositeFeed::default();
        let quiet = started();
        quiet.check(&devices(Some(79.9)), &feed, fans());
        assert_eq!(quiet.duty(80.0, 0.0), 40.0);
        quiet.check(&devices(Some(80.0)), &feed, fans());
        assert_eq!(ended(&quiet), "too_warm");
        assert_eq!(quiet.view()["ended"]["sensor"], "k10temp Tctl");
        // It does not come back by itself when the temperature falls.
        quiet.check(&devices(Some(50.0)), &feed, fans());
        assert_eq!(ended(&quiet), "too_warm");

        let quiet = started();
        quiet.check(&devices(None), &feed, fans());
        assert_eq!(ended(&quiet), "sensor_lost");
    }

    #[test]
    fn a_curve_sensor_has_the_limit_of_its_curve() {
        let feed = CompositeFeed::default();
        let quiet = started();
        let mut hot = devices(Some(50.0));
        hot[1]["sensors"][0]["value"] = json!(55.0);
        quiet.check(&hot, &feed, fans());
        assert_eq!(quiet.view()["ended"]["limit_c"], 55.0);
        assert_eq!(ended(&quiet), "too_warm");
    }

    #[test]
    fn an_untrusted_composite_curve_ends_it() {
        let quiet = Quiet::default();
        let feed = CompositeFeed::default();
        let fans = || Fans {
            outputs: vec!["Mix".into()],
            ..fans()
        };
        quiet.check(&devices(Some(50.0)), &feed, fans());
        assert!(matches!(quiet.start("a"), Err(Reason::SensorLost { .. })));
        let output = |failsafe| freergb_control::curves::CurveOutput {
            percent: 60.0,
            failsafe,
        };
        feed.publish([("Mix".into(), output(false))].into(), Instant::now());
        quiet.check(&devices(Some(50.0)), &feed, fans());
        quiet.start("a").unwrap();
        feed.publish([("Mix".into(), output(true))].into(), Instant::now());
        quiet.check(&devices(Some(50.0)), &feed, fans());
        assert_eq!(quiet.view()["ended"]["sensor"], "Mix");
    }

    #[test]
    fn a_stopped_engine_gives_the_fans_back_without_another_check() {
        let quiet = started();
        quiet.advance(3_500);
        assert_eq!(quiet.duty(80.0, 0.0), 80.0);
        assert!(matches!(quiet.start("a"), Err(Reason::Interrupted)));
        quiet.advance(10_000);
        quiet.check(&devices(Some(50.0)), &CompositeFeed::default(), fans());
        assert_eq!(ended(&quiet), "interrupted");
    }

    #[test]
    fn it_is_over_after_an_hour_and_a_changed_clock_does_not_extend_it() {
        let feed = CompositeFeed::default();
        let quiet = started();
        // The clock is set back a day right after the start.
        let wall = wall_ms() - 86_400_000;
        for second in 1..1800 {
            quiet.advance(2_000);
            quiet.check_at(wall + second * 2_000, &devices(Some(50.0)), &feed, fans());
            assert_eq!(quiet.duty(80.0, 0.0), 40.0, "{second}");
        }
        quiet.advance(2_000);
        quiet.check_at(wall + 3_600_000, &devices(Some(50.0)), &feed, fans());
        assert_eq!(ended(&quiet), "time_over");

        // Set forward, or the computer slept: over at once.
        let quiet = started();
        quiet.check_at(wall_ms() + 7_200_000, &devices(Some(50.0)), &feed, fans());
        assert_eq!(ended(&quiet), "interrupted");
    }

    #[test]
    fn stop_and_fans_that_were_not_checked_yet() {
        let quiet = started();
        quiet.stop();
        assert_eq!(ended(&quiet), "stopped");
        assert!(matches!(quiet.start("b"), Err(Reason::FansChanged)));
        assert!(matches!(
            Quiet::default().start("a"),
            Err(Reason::Interrupted)
        ));
    }
}
