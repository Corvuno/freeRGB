//! Recent samples per sensor. Missing and stale readings leave gaps.

use crate::sensors::Sensor;
use std::collections::{BTreeMap, VecDeque};

const CAPACITY: usize = 600;
const MAX_SENSORS: usize = 128;
/// A graph covers at least this time, so it does not jump at the start.
const MIN_SPAN_S: f64 = 60.0;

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

    /// SVG path in a `w`×`h` box; `fill` closes every piece to the bottom.
    pub fn path(&self, key: &str, w: f32, h: f32, fill: bool) -> String {
        let (Some(series), Some((low, high))) = (self.0.get(key), self.range(key)) else {
            return String::new();
        };
        let end = series.samples.back().map_or(0.0, |s| s.at_s);
        let start = series.samples.front().map_or(0.0, |s| s.at_s);
        let span = (end - start).max(MIN_SPAN_S);
        let place = |s: &Sample, v: f64| {
            let x = (1.0 - (end - s.at_s) / span) as f32 * w;
            let y = (1.0 - (v - low + 1.0) / (high - low + 2.0)) as f32 * h;
            (x, y)
        };
        let mut pieces: Vec<Vec<(f32, f32)>> = vec![Vec::new()];
        for sample in &series.samples {
            match sample.value {
                Some(v) => pieces
                    .last_mut()
                    .expect("never empty")
                    .push(place(sample, v)),
                None => pieces.push(Vec::new()),
            }
        }
        let mut out = String::new();
        for piece in pieces.iter().filter(|p| p.len() > 1) {
            for (i, (x, y)) in piece.iter().enumerate() {
                out += &format!("{}{x:.1} {y:.1} ", if i == 0 { "M" } else { "L" });
            }
            if fill {
                let (first, last) = (piece[0].0, piece[piece.len() - 1].0);
                out += &format!("L{last:.1} {h:.1} L{first:.1} {h:.1} Z ");
            }
        }
        out
    }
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

    #[test]
    fn gaps_split_the_line_and_lost_sensors_expire() {
        let mut h = Histories::default();
        for (at, value) in [Some(1.0), Some(2.0), None, Some(3.0), Some(4.0)]
            .into_iter()
            .enumerate()
        {
            h.observe(one(value), at as f64);
        }
        assert_eq!(h.range("k"), Some((1.0, 4.0)));
        assert_eq!(h.path("k", 100.0, 50.0, false).matches('M').count(), 2);
        assert_eq!(h.path("k", 100.0, 50.0, true).matches('Z').count(), 2);
        h.observe(std::iter::empty(), 5.0);
        assert!(h.range("k").is_some());
        h.observe(std::iter::empty(), 65.0);
        assert!(h.range("k").is_none() && h.path("k", 1.0, 1.0, false).is_empty());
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
