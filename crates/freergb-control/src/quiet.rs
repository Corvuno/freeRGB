//! Quiet mode: for one hour the fans run no faster than the safe floor, then
//! the normal curves take over again. Pure policy on the caller's clocks; it
//! never writes hardware (docs/COOLING_SAFETY.md, "Quiet mode").
//!
//! Quiet mode can only lower a request, and never one of 100 %: that is what
//! every fail-safe and critical-temperature path asks for. The cap holds only
//! while [`QuietRun::check`] is called regularly, so a stalled supervisor
//! gives the fans back their normal speed.
use crate::fan_support::SAFE_FAN_FLOOR;
use crate::sensor_sources::SourceCategory;
use serde::Serialize;
use std::collections::BTreeMap;

pub const DURATION_MS: u64 = 60 * 60 * 1000;
/// Fans are not held back longer than this after the last check.
pub const MAX_CHECK_AGE_MS: u64 = 3_000;
/// A longer pause between two checks ends quiet mode for good.
pub const MAX_CHECK_GAP_MS: u64 = 10_000;
/// The wall clock ran this far ahead of the monotonic one: the computer slept
/// or the clock was changed. Clocks set back do not matter.
pub const CLOCK_JUMP_MS: u64 = 30_000;
/// Starting needs this distance to every limit.
pub const START_MARGIN_C: f32 = 5.0;
/// Distance to the critical temperature of a curve.
pub const CRITICAL_MARGIN_C: f32 = 5.0;

pub const DEFAULT_LIMIT_C: f32 = 80.0;
pub const NVME_LIMIT_C: f32 = 70.0;
pub const DRIVE_LIMIT_C: f32 = 55.0;
pub const LIQUID_LIMIT_C: f32 = 50.0;

/// Limit for a sensor that is always watched, `None` if only curves using it
/// make it count. Hot-spot and memory readings run hotter by design.
pub fn limit_for(category: SourceCategory, id: &str, name: &str) -> Option<f32> {
    let (id, name) = (id.to_ascii_lowercase(), name.to_ascii_lowercase());
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    match category {
        SourceCategory::Cpu => Some(DEFAULT_LIMIT_C),
        SourceCategory::Gpu => (!has(&["junction", "hot", "mem"])).then_some(DEFAULT_LIMIT_C),
        SourceCategory::Liquid => Some(LIQUID_LIMIT_C),
        // NVMe drives also report single chips ("Sensor 1") that run hotter.
        SourceCategory::Storage if id.contains("nvme") => {
            (!name.starts_with("sensor")).then_some(NVME_LIMIT_C)
        }
        SourceCategory::Storage => Some(DRIVE_LIMIT_C),
        _ => None,
    }
}

/// Limit for the sensor a quieted curve follows.
pub fn curve_limit(critical_c: f32) -> f32 {
    (critical_c - CRITICAL_MARGIN_C).min(DEFAULT_LIMIT_C)
}

/// One fresh temperature that counts for quiet mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Watched {
    pub id: String,
    pub name: String,
    pub celsius: f32,
    pub limit_c: f32,
}

/// Why quiet mode ended or could not start.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    TimeOver,
    /// The user ended it.
    Stopped,
    TooWarm {
        sensor: String,
        celsius: f32,
        limit_c: f32,
    },
    SensorLost {
        sensor: String,
    },
    /// Another assignment, a pause, or a fan that faulted.
    FansChanged,
    /// The supervision stalled or the computer slept.
    Interrupted,
    /// The background fan service of Windows did not take part.
    ServiceRefused,
    /// Start only: freeRGB drives no fan that quiet mode may slow down.
    NoFans,
    /// Start only: nothing would tell when it gets too warm.
    NoTemperature,
}

fn too_warm(readings: &[Watched], margin: f32) -> Option<Reason> {
    readings
        .iter()
        .find(|r| !r.celsius.is_finite() || r.celsius >= r.limit_c - margin)
        .map(|r| Reason::TooWarm {
            sensor: r.name.clone(),
            celsius: r.celsius,
            limit_c: r.limit_c,
        })
}

/// Why quiet mode may not start now, if anything.
pub fn refusal(fans: usize, readings: &[Watched]) -> Option<Reason> {
    if fans == 0 {
        Some(Reason::NoFans)
    } else if readings.is_empty() {
        Some(Reason::NoTemperature)
    } else {
        too_warm(readings, START_MARGIN_C)
    }
}

/// Duty while quiet mode holds. `minimum_percent` is the lowest speed the user
/// allows for this fan.
pub fn quiet_duty(requested: f32, minimum_percent: f32) -> f32 {
    if requested >= 100.0 || !requested.is_finite() {
        return requested;
    }
    requested.min(minimum_percent.max(f32::from(SAFE_FAN_FLOOR)))
}

#[derive(Clone, Debug)]
pub struct QuietRun {
    started_ms: u64,
    checked_ms: u64,
    checked_wall_ms: u64,
    /// Sensors present at the start; none of them may disappear.
    sensors: BTreeMap<String, String>,
    /// Exact fan assignments at the start.
    fans: String,
}

impl QuietRun {
    /// Call only when [`refusal`] found nothing.
    pub fn new(now_ms: u64, wall_ms: u64, readings: &[Watched], fans: String) -> Self {
        Self {
            started_ms: now_ms,
            checked_ms: now_ms,
            checked_wall_ms: wall_ms,
            sensors: readings
                .iter()
                .map(|r| (r.id.clone(), r.name.clone()))
                .collect(),
            fans,
        }
    }

    /// Regular check, about once a second. `Some` ends quiet mode.
    pub fn check(
        &mut self,
        now_ms: u64,
        wall_ms: u64,
        readings: &[Watched],
        fans: &str,
    ) -> Option<Reason> {
        let Some(gap) = now_ms.checked_sub(self.checked_ms) else {
            return Some(Reason::Interrupted);
        };
        let wall_gap = wall_ms.saturating_sub(self.checked_wall_ms);
        if self.remaining_ms(now_ms) == 0 {
            return Some(Reason::TimeOver);
        }
        if gap > MAX_CHECK_GAP_MS || wall_gap > gap + CLOCK_JUMP_MS {
            return Some(Reason::Interrupted);
        }
        if let Some(reason) = too_warm(readings, 0.0) {
            return Some(reason);
        }
        // Before the sensors: another assignment may watch other ones.
        if fans != self.fans {
            return Some(Reason::FansChanged);
        }
        let lost = self
            .sensors
            .iter()
            .find(|(id, _)| !readings.iter().any(|r| r.id == **id));
        if let Some((_, name)) = lost {
            return Some(Reason::SensorLost {
                sensor: name.clone(),
            });
        }
        self.checked_ms = now_ms;
        self.checked_wall_ms = wall_ms;
        None
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        now_ms
            .checked_sub(self.started_ms)
            .map_or(0, |run| DURATION_MS.saturating_sub(run))
    }

    /// Whether fans may be held back right now.
    pub fn holds(&self, now_ms: u64) -> bool {
        self.remaining_ms(now_ms) > 0
            && now_ms
                .checked_sub(self.checked_ms)
                .is_some_and(|age| age <= MAX_CHECK_AGE_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: u64 = 1_700_000_000_000;

    fn cpu(celsius: f32) -> Vec<Watched> {
        vec![Watched {
            id: "cpu".into(),
            name: "Tctl".into(),
            celsius,
            limit_c: DEFAULT_LIMIT_C,
        }]
    }
    fn run() -> QuietRun {
        QuietRun::new(0, WALL, &cpu(50.0), "a".into())
    }

    #[test]
    fn duty_is_only_lowered_and_full_speed_always_wins() {
        assert_eq!(quiet_duty(75.0, 0.0), 40.0);
        assert_eq!(quiet_duty(75.0, 55.0), 55.0, "the user's own minimum stays");
        assert_eq!(quiet_duty(30.0, 0.0), 30.0, "never raised");
        assert_eq!(quiet_duty(100.0, 0.0), 100.0);
        assert!(quiet_duty(f32::NAN, 0.0).is_nan());
    }

    #[test]
    fn runs_for_exactly_one_hour() {
        let mut quiet = run();
        for second in 1..3600 {
            let at = second * 1000;
            assert_eq!(quiet.check(at, WALL + at, &cpu(60.0), "a"), None);
            assert!(quiet.holds(at));
        }
        assert!(!quiet.holds(DURATION_MS), "also without another check");
        assert_eq!(
            quiet.check(DURATION_MS, WALL + DURATION_MS, &cpu(60.0), "a"),
            Some(Reason::TimeOver)
        );
    }

    #[test]
    fn heat_a_lost_sensor_and_changed_fans_end_it() {
        assert!(matches!(
            run().check(1000, WALL + 1000, &cpu(80.0), "a"),
            Some(Reason::TooWarm { .. })
        ));
        assert!(matches!(
            run().check(1000, WALL + 1000, &cpu(f32::NAN), "a"),
            Some(Reason::TooWarm { .. })
        ));
        assert_eq!(
            run().check(1000, WALL + 1000, &[], "a"),
            Some(Reason::SensorLost {
                sensor: "Tctl".into()
            })
        );
        assert_eq!(
            run().check(1000, WALL + 1000, &cpu(50.0), "b"),
            Some(Reason::FansChanged)
        );
        // A sensor that appears later counts from then on.
        let mut both = cpu(50.0);
        both.push(Watched {
            id: "gpu".into(),
            celsius: 81.0,
            ..both[0].clone()
        });
        assert!(matches!(
            run().check(1000, WALL + 1000, &both, "a"),
            Some(Reason::TooWarm { .. })
        ));
    }

    #[test]
    fn stalls_release_the_fans_and_long_ones_end_it() {
        let mut quiet = run();
        assert!(quiet.holds(3000));
        assert!(!quiet.holds(3001));
        assert_eq!(quiet.check(9000, WALL + 9000, &cpu(50.0), "a"), None);
        assert!(quiet.holds(9000), "a short stall resumes");
        assert_eq!(
            quiet.check(19_001, WALL + 19_001, &cpu(50.0), "a"),
            Some(Reason::Interrupted)
        );
    }

    #[test]
    fn clock_changes_never_make_it_longer() {
        // Set back a day: only the monotonic clock counts.
        let mut quiet = run();
        for second in 1..3600 {
            let wall = WALL - 86_400_000 + second * 1000;
            assert_eq!(quiet.check(second * 1000, wall, &cpu(50.0), "a"), None);
        }
        assert_eq!(quiet.remaining_ms(3_599_000), 1000);
        // Sleep (Linux stops the monotonic clock) or a clock set forward.
        assert_eq!(
            run().check(1000, WALL + 3_600_000, &cpu(50.0), "a"),
            Some(Reason::Interrupted)
        );
        // A monotonic clock that runs backwards is broken.
        let mut quiet = QuietRun::new(5000, WALL, &cpu(50.0), "a".into());
        assert!(!quiet.holds(4000));
        assert_eq!(
            quiet.check(4000, WALL, &cpu(50.0), "a"),
            Some(Reason::Interrupted)
        );
    }

    #[test]
    fn start_needs_fans_a_sensor_and_some_distance() {
        assert_eq!(refusal(0, &cpu(50.0)), Some(Reason::NoFans));
        assert_eq!(refusal(1, &[]), Some(Reason::NoTemperature));
        assert!(matches!(
            refusal(1, &cpu(75.0)),
            Some(Reason::TooWarm { .. })
        ));
        assert_eq!(refusal(1, &cpu(74.9)), None);
    }

    #[test]
    fn limits_follow_the_kind_of_sensor() {
        use SourceCategory::*;
        assert_eq!(limit_for(Cpu, "k10temp@x/temp1", "Tctl"), Some(80.0));
        assert_eq!(limit_for(Gpu, "amdgpu@x/temp1", "edge"), Some(80.0));
        assert_eq!(limit_for(Gpu, "amdgpu@x/temp2", "junction"), None);
        assert_eq!(limit_for(Gpu, "/gpu-nvidia/0", "GPU Hot Spot"), None);
        assert_eq!(limit_for(Storage, "nvme@x/temp1", "Composite"), Some(70.0));
        assert_eq!(limit_for(Storage, "nvme@x/temp2", "Sensor 1"), None);
        assert_eq!(limit_for(Storage, "drivetemp@x", "Temp"), Some(55.0));
        assert_eq!(limit_for(Liquid, "x", "Coolant"), Some(50.0));
        assert_eq!(limit_for(Motherboard, "nct6798@x/temp7", "AUXTIN"), None);
        assert_eq!(curve_limit(85.0), 80.0);
        assert_eq!(curve_limit(60.0), 55.0);
        assert_eq!(curve_limit(100.0), 80.0);
    }
}
