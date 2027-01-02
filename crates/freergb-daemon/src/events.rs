//! `events.subscribe`: pushes state changes to a connected client.
//!
//! Each subscriber runs on its own task and compares snapshots of the engine
//! with what it sent last. Nothing is queued: while a client is slow to read,
//! later changes collapse into one, and the render thread never waits for it.

use crate::{external, lock, SharedEngine};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_SUBSCRIBERS: usize = 16;
pub const DEFAULT_FRAME_RATE: u64 = 15;
pub const MAX_FRAME_RATE: u64 = 30;
/// A client that does not take a message for this long is disconnected.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const STATE_INTERVAL: Duration = Duration::from_millis(200);
const SENSOR_INTERVAL: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    Lighting,
    Devices,
    Sensors,
    Cooling,
    Frames,
    Canvas,
}

impl Topic {
    pub const ALL: [Topic; 6] = [
        Topic::Lighting,
        Topic::Devices,
        Topic::Sensors,
        Topic::Cooling,
        Topic::Frames,
        Topic::Canvas,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Topic::Lighting => "lighting",
            Topic::Devices => "devices",
            Topic::Sensors => "sensors",
            Topic::Cooling => "cooling",
            Topic::Frames => "frames",
            Topic::Canvas => "canvas",
        }
    }

    fn interval(self, frame: Duration) -> Duration {
        match self {
            Topic::Frames | Topic::Canvas => frame,
            Topic::Sensors => SENSOR_INTERVAL,
            _ => STATE_INTERVAL,
        }
    }
}

/// Frees the subscriber slot when the connection ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Subscription {
    topics: BTreeSet<Topic>,
    frame_interval: Duration,
    _slot: Slot,
    _canvas: Option<Slot>,
}

impl Subscription {
    /// Errors: -32602 bad parameters, -32005 too many subscribers.
    pub fn new(engine: &SharedEngine, params: &Value) -> Result<Self, (i64, String)> {
        let bad = |m: String| (-32602, format!("invalid params: {m}"));
        let names = params["topics"]
            .as_array()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| bad("topics must be a non-empty array".into()))?;
        let topics = names
            .iter()
            .map(|name| {
                Topic::ALL
                    .into_iter()
                    .find(|t| Some(t.name()) == name.as_str())
                    .ok_or_else(|| bad(format!("unknown topic {name}")))
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        let rate = match &params["frame_rate"] {
            Value::Null => DEFAULT_FRAME_RATE,
            v => v
                .as_u64()
                .filter(|r| (1..=MAX_FRAME_RATE).contains(r))
                .ok_or_else(|| bad(format!("frame_rate must be 1..{MAX_FRAME_RATE}")))?,
        };
        let count = lock(engine).subscribers.clone();
        // `try_update` needs a newer Rust than the workspace minimum.
        #[allow(deprecated)]
        let taken = count.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < MAX_SUBSCRIBERS).then_some(n + 1)
        });
        taken.map_err(|_| (-32005, "too many event subscribers".to_owned()))?;
        let canvas = topics.contains(&Topic::Canvas).then(|| {
            let count = lock(engine).canvas_watchers.clone();
            count.fetch_add(1, Ordering::SeqCst);
            Slot(count)
        });
        Ok(Self {
            topics,
            frame_interval: Duration::from_millis(1000 / rate),
            _slot: Slot(count),
            _canvas: canvas,
        })
    }

    pub fn describe(&self) -> Value {
        json!({
            "topics": self.topics.iter().map(|t| t.name()).collect::<Vec<_>>(),
            "frame_interval_ms": self.frame_interval.as_millis() as u64,
            "frames_push": external::limits(),
        })
    }
}

/// What one subscriber has already been told.
#[derive(Default)]
struct Sent {
    /// Comparison value per state topic.
    state: BTreeMap<Topic, Value>,
    frames: BTreeMap<String, String>,
    due: BTreeMap<Topic, Instant>,
}

impl Sent {
    /// Messages for everything that changed among the topics that are due.
    fn collect(&mut self, engine: &SharedEngine, sub_topics: &[(Topic, Duration)]) -> Vec<String> {
        let now = Instant::now();
        let mut messages = Vec::new();
        for &(topic, interval) in sub_topics {
            // A tick that comes a little early must not cost a whole round.
            if (self.due.get(&topic)).is_some_and(|due| now + interval / 4 < *due) {
                continue;
            }
            self.due.insert(topic, now + interval);
            let data = match topic {
                Topic::Frames => self.changed_frames(engine),
                Topic::Canvas => {
                    let (main, lively) = lock(engine).shown_canvas();
                    let (width, height) = crate::engine::CANVAS_VIEW;
                    let data = json!({
                        "width": width,
                        "height": height,
                        "main": external::encode_pixels(&main),
                        "lively": lively.map(|l| external::encode_pixels(&l)),
                    });
                    (self.state.get(&topic) != Some(&data)).then(|| {
                        self.state.insert(topic, data.clone());
                        data
                    })
                }
                _ => {
                    let (data, key) = snapshot(engine, topic);
                    (self.state.get(&topic) != Some(&key)).then(|| {
                        self.state.insert(topic, key);
                        data
                    })
                }
            };
            if let Some(data) = data {
                messages.push(
                    json!({"jsonrpc":"2.0","method":"events.changed",
                        "params":{"topic":topic.name(),"data":data}})
                    .to_string(),
                );
            }
        }
        messages
    }

    /// Only devices whose colours changed; `null` marks one that went away.
    fn changed_frames(&mut self, engine: &SharedEngine) -> Option<Value> {
        let shown = lock(engine).shown_frames();
        let mut changed = Map::new();
        let mut present = BTreeSet::new();
        for (id, frame) in shown {
            let pixels = external::encode_pixels(frame.colors());
            if self.frames.get(&id) != Some(&pixels) {
                changed.insert(id.clone(), Value::String(pixels.clone()));
                self.frames.insert(id.clone(), pixels);
            }
            present.insert(id);
        }
        self.frames.retain(|id, _| {
            let keep = present.contains(id);
            if !keep {
                changed.insert(id.clone(), Value::Null);
            }
            keep
        });
        (!changed.is_empty()).then_some(Value::Object(changed))
    }
}

/// `(data to send, value that decides whether it changed)`.
fn snapshot(engine: &SharedEngine, topic: Topic) -> (Value, Value) {
    let engine = lock(engine);
    let data = match topic {
        Topic::Lighting => json!({
            "effect": engine.effect(),
            "brightness": engine.brightness(),
            "paused": engine.lighting_paused(),
            "conflicts": engine.conflicts(),
        }),
        Topic::Devices => {
            let mut devices = json!(engine.devices());
            for device in devices.as_array_mut().into_iter().flatten() {
                if let Some(device) = device.as_object_mut() {
                    // Counters and readings change all the time; readings have
                    // their own topic.
                    device.remove("frames");
                    device.remove("dropped");
                    device.remove("sensors");
                }
            }
            devices
        }
        Topic::Sensors => {
            let data = json!(engine.monitoring_sensors());
            let mut key = data.clone();
            for entry in key.as_array_mut().into_iter().flatten() {
                if let Some(sensor) = entry["sensor"].as_object_mut() {
                    sensor.remove("age_ms");
                }
            }
            return (data, key);
        }
        Topic::Cooling => json!({"sessions": engine.cooling_sessions.active()}),
        Topic::Frames | Topic::Canvas => Value::Null,
    };
    (data.clone(), data)
}

/// Sends events until the client closes, writes anything, or stops reading.
/// The first message of each topic carries the current state.
pub async fn stream<R, W>(engine: SharedEngine, sub: Subscription, reader: &mut R, writer: &mut W)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let topics: Vec<(Topic, Duration)> = sub
        .topics
        .iter()
        .map(|t| (*t, t.interval(sub.frame_interval)))
        .collect();
    let period = topics
        .iter()
        .map(|(_, interval)| *interval)
        .min()
        .unwrap_or(STATE_INTERVAL);
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sent = Sent::default();
    loop {
        tokio::select! {
            _ = reader.fill_buf() => return,
            _ = ticker.tick() => {}
        }
        let (e, t) = (engine.clone(), topics.clone());
        let Ok((messages, back)) = tokio::task::spawn_blocking(move || {
            let messages = sent.collect(&e, &t);
            (messages, sent)
        })
        .await
        else {
            return;
        };
        sent = back;
        for mut message in messages {
            message.push('\n');
            let write = async {
                writer.write_all(message.as_bytes()).await?;
                writer.flush().await
            };
            if !matches!(tokio::time::timeout(WRITE_TIMEOUT, write).await, Ok(Ok(()))) {
                tracing::debug!("event subscriber stopped reading, disconnected");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use freergb_core::Rgb;
    use freergb_effects::EffectSpec;
    use std::sync::Mutex;
    use tokio::io::BufReader;

    fn engine() -> SharedEngine {
        Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::RED },
            30,
        )))
    }

    async fn next(lines: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
            .await
            .expect("event in time")
            .unwrap()
            .expect("stream open");
        serde_json::from_str(&line).unwrap()
    }

    #[tokio::test]
    async fn sends_the_current_state_then_only_changes_and_ends_with_the_client() {
        let engine = engine();
        let sub = Subscription::new(&engine, &json!({"topics":["lighting"]})).unwrap();
        let (client, server) = tokio::io::duplex(4096);
        let (mut input, _keep_open) = tokio::io::duplex(16);
        let task = {
            let engine = engine.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut input);
                let mut writer = server;
                stream(engine, sub, &mut reader, &mut writer).await;
            })
        };
        let mut lines = BufReader::new(client).lines();
        let first = next(&mut lines).await;
        assert_eq!(first["method"], "events.changed");
        assert_eq!(first["params"]["topic"], "lighting");
        assert_eq!(first["params"]["data"]["brightness"], 1.0);
        lock(&engine).set_brightness(0.5);
        assert_eq!(next(&mut lines).await["params"]["data"]["brightness"], 0.5);
        assert!(
            tokio::time::timeout(Duration::from_millis(500), lines.next_line())
                .await
                .is_err(),
            "unchanged state is not repeated"
        );
        drop(_keep_open);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lock(&engine).subscribers.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_canvas_is_sent_when_it_changes() {
        let engine = engine();
        let sub = Subscription::new(&engine, &json!({"topics":["canvas"]})).unwrap();
        assert_eq!(lock(&engine).canvas_watchers.load(Ordering::SeqCst), 1);
        lock(&engine).tick(Instant::now());
        let mut sent = Sent::default();
        let topics = [(Topic::Canvas, Duration::ZERO)];
        let first: Value = serde_json::from_str(&sent.collect(&engine, &topics)[0]).unwrap();
        let data = &first["params"]["data"];
        assert_eq!((&data["width"], &data["height"]), (&json!(96), &json!(60)));
        assert_eq!(data["main"], "ff0000".repeat(96 * 60));
        assert!(data["lively"].is_null());
        assert!(sent.collect(&engine, &topics).is_empty());
        drop(sub);
        assert_eq!(lock(&engine).canvas_watchers.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_stops_reading_is_dropped_without_holding_the_engine() {
        let engine = engine();
        let sub = Subscription::new(&engine, &json!({"topics":["lighting"]})).unwrap();
        // Far too small for one message, and never read.
        let (_client, mut writer) = tokio::io::duplex(8);
        let (input, _keep_open) = tokio::io::duplex(16);
        let task = {
            let engine = engine.clone();
            tokio::spawn(async move {
                stream(engine, sub, &mut BufReader::new(input), &mut writer).await;
            })
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(engine.try_lock().is_ok());
        lock(&engine).tick(Instant::now());
        tokio::time::timeout(WRITE_TIMEOUT * 3, task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lock(&engine).subscribers.load(Ordering::SeqCst), 0);
    }
}
