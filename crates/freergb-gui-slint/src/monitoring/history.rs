//! Recent samples per sensor. The graph is a calm line for the eye: smoothed,
//! and drawn across missing readings. The numbers on the page stay measured.

use crate::sensors::Sensor;
use std::collections::{BTreeMap, VecDeque};

const CAPACITY: usize = 600;
const MAX_SENSORS: usize = 128;
/// A graph covers at least this time, so it does not jump at the start.
const MIN_SPAN_S: f64 = 60.0;
/// The graph shows at least this much of a unit, or this share of the value,
/// from bottom to top, so that a sensor flipping between two steps looks calm.
const MIN_RANGE: f64 = 6.0;
const MIN_RANGE_SHARE: f64 = 0.1;
/// Distance of the points of a graph in pixels.
const STEP: f32 = 2.0;

#[derive(Clone, Copy, Debug)]
struct Sample {
    at_s: f64,
    value: Option<f64>,
}

#[derive(Default)]
struct Series {
    samples: VecDeque<Sample>,
    last_seen: f64,
}

#[derive(Default)]
pub struct Histories(BTreeMap<String, Series>);

impl Histories {
    /// Adds one sample to every series; readings only count while `live`.
    pub fn observe<'a>(
        &mut self,
        readings: impl Iterator<Item = (String, Option<f64>)> + 'a,
        now_s: f64,
    ) {
        let mut current = BTreeMap::new();
        for (key, value) in readings {
            if !self.0.contains_key(&key) && self.0.len() >= MAX_SENSORS {
                continue;
            }
            self.0.entry(key.clone()).or_default().last_seen = now_s;
            current.insert(key, value.filter(|v| v.is_finite()));
        }
        self.0.retain(|_, s| now_s - s.last_seen <= 60.0);
        for (key, series) in &mut self.0 {
            if series.samples.len() == CAPACITY {
                series.samples.pop_front();
            }
            series.samples.push_back(Sample {
                at_s: now_s,
                value: current.get(key).copied().flatten(),
            });
        }
    }

    pub fn range(&self, key: &str) -> Option<(f64, f64)> {
        let mut values = self.0.get(key)?.samples.iter().filter_map(|s| s.value);
        let first = values.next()?;
        Some(values.fold((first, first), |(low, high), v| (low.min(v), high.max(v))))
    }

    /// SVG path in a `w`×`h` box; `fill` closes it to the bottom. Missing
    /// readings are bridged, but the line ends at the last one: a sensor that
    /// fell silent leaves the rest of the graph empty.
    pub fn path(&self, key: &str, w: f32, h: f32, fill: bool) -> String {
        let (Some(series), Some((low, high))) = (self.0.get(key), self.range(key)) else {
            return String::new();
        };
        let end = series.samples.back().map_or(0.0, |s| s.at_s);
        let start = series.samples.front().map_or(0.0, |s| s.at_s);
        let span = (end - start).max(MIN_SPAN_S);
        let line = bridged(&series.samples);
        let (Some(first), Some(last)) = (line.first(), line.last()) else {
            return String::new();
        };
        if first.0 >= last.0 {
            return String::new();
        }
        let range = (high - low + 2.0)
            .max(MIN_RANGE)
            .max(high.abs() * MIN_RANGE_SHARE);
        let bottom = (low + high - range) / 2.0;
        let x_of = |at: f64| (1.0 - (end - at) / span) as f32 * w;
        let (left, right) = (x_of(first.0), x_of(last.0));
        let count = ((right - left) / STEP).ceil().max(1.0) as usize;
        let mut out = String::new();
        for i in 0..=count {
            let at = first.0 + (last.0 - first.0) * i as f64 / count as f64;
            let value = smooth(&line, at, (span / 50.0).clamp(3.0, 12.0));
            let y = (1.0 - (value - bottom) / range) as f32 * h;
            let command = if i == 0 { "M" } else { "L" };
            out += &format!("{command}{:.1} {y:.1} ", x_of(at));
        }
        if fill {
            out += &format!("L{right:.1} {h:.1} L{left:.1} {h:.1} Z ");
        }
        out
    }
}

/// Time and value of all samples between the first and the last reading;
/// missing ones lie on the straight line between their neighbours.
fn bridged(samples: &VecDeque<Sample>) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(samples.len());
    let mut missing = Vec::new();
    for sample in samples {
        let Some(value) = sample.value else {
            missing.push(sample.at_s);
            continue;
        };
        if let Some(&(from, before)) = out.last() {
            let length = sample.at_s - from;
            out.extend(missing.iter().map(|at| {
                let share = if length > 0.0 {
                    (at - from) / length
                } else {
                    0.0
                };
                (*at, before + (value - before) * share)
            }));
        }
        missing.clear();
        out.push((sample.at_s, value));
    }
    out
}

/// Weighted mean of the readings around `at` (a bell curve `width` seconds
/// wide). A mean never leaves the range of the measured values.
fn smooth(line: &[(f64, f64)], at: f64, width: f64) -> f64 {
    let near = line.partition_point(|(t, _)| *t < at - 3.0 * width)
        ..line.partition_point(|(t, _)| *t <= at + 3.0 * width);
    let (mut sum, mut weights) = (0.0, 0.0);
    for (t, value) in &line[near] {
        let weight = (-0.5 * ((t - at) / width).powi(2)).exp();
        sum += weight * value;
        weights += weight;
    }
    if weights > 0.0 {
        return sum / weights;
    }
    // No sample near, for example after the computer slept.
    let next = line.partition_point(|(t, _)| *t < at).min(line.len() - 1);
    let ((t0, v0), (t1, v1)) = (line[next.saturating_sub(1)], line[next]);
    let share = if t1 > t0 { (at - t0) / (t1 - t0) } else { 1.0 };
    v0 + (v1 - v0) * share.clamp(0.0, 1.0)
}

/// What a sensor contributes: nothing unless its reading is current.
pub fn reading(sensor: &Sensor, live: bool) -> (String, Option<f64>) {
    (sensor.key(), sensor.fresh_value().filter(|_| live))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(value: Option<f64>) -> impl Iterator<Item = (String, Option<f64>)> {
        std::iter::once(("k".to_owned(), value))
    }

    fn history(values: impl IntoIterator<Item = Option<f64>>) -> Histories {
        let mut h = Histories::default();
        for (at, value) in values.into_iter().enumerate() {
            h.observe(one(value), at as f64);
        }
        h
    }

    /// The points of the drawn line in a box of 100 x 60.
    fn points(h: &Histories) -> Vec<(f32, f32)> {
        let path = h.path("k", 100.0, 60.0, false);
        let numbers: Vec<f32> = path
            .replace(['M', 'L'], "")
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        numbers
            .as_chunks()
            .0
            .iter()
            .map(|[x, y]| (*x, *y))
            .collect()
    }

    #[test]
    fn missing_readings_are_bridged_by_one_line() {
        let values = (0..100).map(|i| (!(20..60).contains(&i)).then_some(f64::from(i)));
        let h = history(values);
        assert_eq!(h.path("k", 100.0, 60.0, false).matches('M').count(), 1);
        assert_eq!(h.path("k", 100.0, 60.0, true).matches('Z').count(), 1);
        let line = points(&h);
        assert!(line.windows(2).all(|p| p[1].0 - p[0].0 < 3.0));
        assert!(line.windows(2).all(|p| p[1].1 <= p[0].1), "keeps rising");
    }

    #[test]
    fn a_silent_sensor_stops_and_a_lost_one_expires() {
        let mut h = history((0..100).map(|i| (i < 50).then_some(30.0)));
        let last = points(&h).last().unwrap().0;
        assert!((49.0..51.0).contains(&last), "the rest stays empty: {last}");
        h.observe(std::iter::empty(), 100.0);
        assert!(h.range("k").is_some());
        h.observe(std::iter::empty(), 161.0);
        assert!(h.range("k").is_none() && h.path("k", 1.0, 1.0, false).is_empty());
    }

    #[test]
    fn a_sensor_between_two_steps_looks_calm() {
        // Irregular, as measured on a real motherboard sensor.
        let h = history((0..600).map(|i| Some(18.0 + f64::from(u8::from(i * i % 7 < 3)))));
        let line = points(&h);
        let heights = || line.iter().map(|p| p.1);
        let spread = heights().fold(0.0, f32::max) - heights().fold(60.0, f32::min);
        assert!(spread < 4.0, "{spread}");
        assert_eq!(h.range("k"), Some((18.0, 19.0)), "numbers stay measured");
    }

    #[test]
    fn the_line_never_leaves_the_measured_range() {
        let values = [40.0, 40.0, 100.0, 100.0, 40.0, 70.0];
        let h = history((0..300).map(|i| Some(values[i / 9 % values.len()])));
        // 62 percent fill the height, one of them above and one below.
        for (_, y) in points(&h) {
            assert!((0.9..=59.1).contains(&y), "{y}");
        }
    }

    #[test]
    fn a_long_sleep_is_bridged_too() {
        let mut h = history([Some(20.0), Some(20.0)]);
        h.observe(one(Some(50.0)), 5000.0);
        assert!(points(&h)
            .iter()
            .all(|(x, y)| x.is_finite() && y.is_finite()));
    }

    #[test]
    fn only_recent_samples_are_kept() {
        let mut h = Histories::default();
        for at in 0..1000 {
            h.observe(one(Some(f64::from(at))), f64::from(at));
        }
        assert_eq!(h.0["k"].samples.len(), CAPACITY);
        assert_eq!(h.range("k"), Some((400.0, 999.0)));
    }
}
