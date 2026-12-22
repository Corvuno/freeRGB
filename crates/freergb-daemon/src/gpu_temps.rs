//! Graphics card temperatures from the vendor driver (NVML, ADLX), read-only.
//!
//! They feed the Manual interlock of the GPU fans and are curve sources. Each
//! vendor API is polled on its own thread, so a slow driver never delays the
//! render loop. Only cards with a controllable fan are polled: laptop GPUs
//! usually have none, and polling would keep them from powering down.
//!
//! A sample is stamped *before* its read and never renewed: a failed read has
//! no value, and a hanging one lets the last sample go stale.
use crate::mainboard::SensorEntry;
use freergb_control::manual_interlock::DEFAULT_MAX_SENSOR_AGE_MS;
use freergb_device_api::SensorReading;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const PROVIDER: &str = "gpu.driver";
pub const STALE: Duration = Duration::from_millis(DEFAULT_MAX_SENSOR_AGE_MS);
const INTERVAL: Duration = Duration::from_millis(500);
const STOP_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuTemperatures {
    pub core_c: Option<f32>,
    pub hotspot_c: Option<f32>,
}

impl GpuTemperatures {
    /// Value for the Manual interlock. The hotspot is never cooler than the
    /// core, so it is a safe stand-in when the core reading is missing.
    pub fn interlock_c(&self) -> Option<f32> {
        self.core_c.or(self.hotspot_c)
    }
}

/// Reads one card, named by the fan id without its `/fan<N>` suffix.
pub type Reader = Box<dyn FnMut(&str) -> GpuTemperatures + Send>;

#[derive(Clone, Debug)]
struct Card {
    name: String,
    sample: Option<(Instant, GpuTemperatures)>,
    /// Metrics this card has reported at least once.
    seen: (bool, bool),
}

type Cards = Arc<Mutex<BTreeMap<String, Card>>>;

#[derive(Default)]
pub struct GpuTemps {
    cards: Cards,
    /// Dropping a sender stops its thread.
    workers: Vec<(mpsc::Sender<()>, JoinHandle<()>)>,
}

pub fn gpu_of(fan_id: &str) -> &str {
    fan_id.rsplit_once("/fan").map_or(fan_id, |(gpu, _)| gpu)
}

fn lock(cards: &Cards) -> std::sync::MutexGuard<'_, BTreeMap<String, Card>> {
    cards.lock().unwrap_or_else(|e| e.into_inner())
}

fn record(cards: &Cards, gpu: &str, at: Instant, value: GpuTemperatures) {
    if let Some(card) = lock(cards).get_mut(gpu) {
        card.seen.0 |= value.core_c.is_some();
        card.seen.1 |= value.hotspot_c.is_some();
        card.sample = Some((at, value));
    }
}

impl GpuTemps {
    /// Registers `gpus` (id, name) and polls them until this value is dropped.
    pub fn start(&mut self, gpus: Vec<(String, String)>, mut reader: Reader) {
        if gpus.is_empty() {
            return;
        }
        for (id, name) in &gpus {
            self.add(id, name);
        }
        let cards = self.cards.clone();
        let (stop, stopped) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("gpu-temperatures".into())
            .spawn(move || loop {
                for (id, _) in &gpus {
                    let at = Instant::now();
                    let value = reader(id);
                    record(&cards, id, at, value);
                }
                if stopped.recv_timeout(INTERVAL) != Err(mpsc::RecvTimeoutError::Timeout) {
                    return;
                }
            });
        match worker {
            Ok(worker) => self.workers.push((stop, worker)),
            Err(error) => tracing::warn!(%error, "GPU temperatures not available"),
        }
    }

    fn add(&self, gpu: &str, name: &str) {
        let card = Card {
            name: name.into(),
            sample: None,
            seen: (false, false),
        };
        lock(&self.cards).insert(gpu.into(), card);
    }

    /// Last sample with its acquisition time; the caller checks its age.
    pub fn sample(&self, gpu: &str) -> Option<(Instant, GpuTemperatures)> {
        lock(&self.cards).get(gpu)?.sample
    }

    /// Sample that is not older than [`STALE`].
    pub fn fresh(&self, gpu: &str) -> GpuTemperatures {
        self.sample(gpu)
            .filter(|(at, _)| at.elapsed() <= STALE)
            .map_or_else(Default::default, |(_, value)| value)
    }

    pub fn sensors(&self) -> Vec<SensorEntry> {
        let mut out = Vec::new();
        for (gpu, card) in lock(&self.cards).iter() {
            let Some((at, value)) = card.sample else {
                continue;
            };
            let age = at.elapsed();
            for (seen, id, name, celsius) in [
                (card.seen.0, "core", "GPU Core (driver)", value.core_c),
                (
                    card.seen.1,
                    "hotspot",
                    "GPU Hot Spot (driver)",
                    value.hotspot_c,
                ),
            ] {
                if !seen {
                    continue;
                }
                out.push(SensorEntry {
                    provider: PROVIDER,
                    device_id: gpu.clone(),
                    device_name: card.name.clone(),
                    sensor: SensorReading {
                        id: format!("temperature/{id}"),
                        name: name.into(),
                        unit: "°C".into(),
                        value: celsius.filter(|_| age <= STALE).map(f64::from),
                        age_ms: age.as_millis().min(u128::from(u64::MAX)) as u64,
                    },
                });
            }
        }
        out
    }

    #[cfg(test)]
    pub fn set_for_test(&self, gpu: &str, at: Instant, core_c: Option<f32>) {
        if !lock(&self.cards).contains_key(gpu) {
            self.add(gpu, "Simulated GPU");
        }
        let value = GpuTemperatures {
            core_c,
            hotspot_c: None,
        };
        record(&self.cards, gpu, at, value);
    }
}

impl Drop for GpuTemps {
    fn drop(&mut self) {
        let deadline = Instant::now() + STOP_WAIT;
        for (stop, worker) in self.workers.drain(..) {
            drop(stop);
            // A thread stuck in a driver call is left behind on purpose.
            while !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn wait(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn core(core_c: Option<f32>) -> GpuTemperatures {
        GpuTemperatures {
            core_c,
            hotspot_c: None,
        }
    }

    #[test]
    fn fan_ids_name_their_card() {
        assert_eq!(gpu_of("nvml:GPU-1a-2b/fan1"), "nvml:GPU-1a-2b");
        assert_eq!(gpu_of("adlx:768/fan0"), "adlx:768");
        assert_eq!(gpu_of("odd"), "odd");
    }

    #[test]
    fn polled_values_become_sources_and_failed_reads_lose_their_value() {
        let fail = Arc::new(AtomicBool::new(false));
        let mut temps = GpuTemps::default();
        assert!(temps.sensors().is_empty());
        let failing = fail.clone();
        temps.start(
            vec![("adlx:7".into(), "Card".into())],
            Box::new(move |_| core((!failing.load(Ordering::SeqCst)).then_some(61.0))),
        );
        wait(|| temps.fresh("adlx:7").core_c == Some(61.0));
        let sensors = temps.sensors();
        assert_eq!(sensors.len(), 1, "a metric never reported is not listed");
        assert_eq!(sensors[0].sensor.value, Some(61.0));
        fail.store(true, Ordering::SeqCst);
        wait(|| temps.fresh("adlx:7").core_c.is_none());
        let sensors = temps.sensors();
        assert_eq!(sensors.len(), 1, "a known source stays listed");
        assert_eq!(sensors[0].sensor.value, None);
    }

    #[test]
    fn a_hanging_driver_never_blocks_and_its_last_sample_ages() {
        let mut temps = GpuTemps::default();
        let (release, blocked) = mpsc::channel::<()>();
        let mut reads = 0;
        temps.start(
            vec![("nvml:a".into(), "Card".into())],
            Box::new(move |_| {
                reads += 1;
                if reads > 1 {
                    let _ = blocked.recv();
                }
                core(Some(50.0))
            }),
        );
        wait(|| temps.sample("nvml:a").is_some());
        let (at, _) = temps.sample("nvml:a").unwrap();
        std::thread::sleep(INTERVAL * 2);
        assert_eq!(temps.sample("nvml:a").unwrap().0, at, "not renewed");
        let begun = Instant::now();
        drop(temps);
        assert!(begun.elapsed() < STOP_WAIT * 2);
        drop(release);
    }

    #[test]
    fn stale_samples_have_no_value() {
        let temps = GpuTemps::default();
        let Some(old) = Instant::now().checked_sub(STALE + Duration::from_millis(100)) else {
            return;
        };
        temps.set_for_test("nvml:a", old, Some(50.0));
        assert_eq!(temps.fresh("nvml:a"), GpuTemperatures::default());
        assert_eq!(temps.sensors()[0].sensor.value, None);
    }

    #[test]
    fn hotspot_stands_in_for_a_missing_core_value() {
        let both = GpuTemperatures {
            core_c: Some(60.0),
            hotspot_c: Some(75.0),
        };
        assert_eq!(both.interlock_c(), Some(60.0));
        let hotspot = GpuTemperatures {
            core_c: None,
            ..both
        };
        assert_eq!(hotspot.interlock_c(), Some(75.0));
        assert_eq!(GpuTemperatures::default().interlock_c(), None);
    }
}
