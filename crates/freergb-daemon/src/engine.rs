//! Render engine: the main effect draws onto a shared canvas, every device samples
//! its region, applies its colour correction and receives the frame. Devices and
//! zones can have an effect of their own (`device_effects`).
//!
//! Each device runs on its own worker thread that owns the device. `tick`
//! only renders and drops the newest frame into the worker's slot; a slow
//! device skips stale frames instead of slowing the others down. Workers also
//! handle connecting and retrying with a fixed back-off.

use crate::device_effects::{self, Assignments, DeviceEffects, Needs, Running};
use crate::state;
use freergb_core::{
    Balance, Block, Canvas, ColorCorrection, Frame, LedLayout, Orientation, Region, MAX_BOOST,
};
use freergb_device_api::{DeviceId, DeviceInfo, DeviceStatus, RgbDevice};
use freergb_effects::{Effect, EffectSpec};
use freergb_plugins::{Access, Manifest, ProcessDevice};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const RETRY_INTERVAL: Duration = Duration::from_secs(2);
/// One slow rise and fall: far below any flash/strobe rate.
pub const LIGHT_TEST: Duration = Duration::from_millis(2400);
/// Upper bound for the exponential reconnect back-off.
pub const MAX_RETRY: Duration = Duration::from_secs(60);
/// How long every device shows `COMPARE` while the brightness of a header changes.
const COMPARE_TIME: Duration = Duration::from_secs(6);
/// Contains all three channels.
const COMPARE: freergb_core::Rgb = freergb_core::Rgb::new(115, 63, 249);
/// Matching ends when the app has not asked for it for this long.
const MATCH_TIME: Duration = Duration::from_secs(3);

/// What is matched to the other lights.
#[derive(Clone, Debug, PartialEq)]
pub enum MatchTarget {
    Device(String),
    /// A motherboard header.
    Header {
        key: String,
        header: usize,
    },
}

impl MatchTarget {
    fn is_device(&self, id: &str) -> bool {
        matches!(self, Self::Device(own) if own == id)
    }
}

/// One colour on all lights, to match one of them to the others by eye.
#[derive(Clone, Debug)]
pub struct MatchView {
    pub target: MatchTarget,
    pub balance: Balance,
    pub color: freergb_core::Rgb,
    /// Share of `color` that the others show.
    pub others: f32,
}

const CANVAS_W: usize = 320;
const CANVAS_H: usize = 200;
/// How long an idle worker sleeps before re-checking retries / stop.
const WORKER_POLL: Duration = Duration::from_millis(100);

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the engine and the API may see of a device without touching it.
#[derive(Debug, Clone)]
struct View {
    key_map: std::collections::BTreeMap<u16, usize>,
    sensors: Vec<freergb_device_api::SensorReading>,
    sensor_snapshot_at: Instant,
    info: DeviceInfo,
    status: DeviceStatus,
    layout: LedLayout,
    frames: u64,
    dropped: u64,
    last_error: Option<String>,
    /// What the lights look like now; kept only while someone subscribes.
    shown: Option<Frame>,
}

/// Newest pending frame for a worker (`None` = nothing new).
type Slot = Arc<(Mutex<Option<Frame>>, Condvar)>;

pub(crate) struct ModeWork {
    pub command: Value,
    pub deadline: Instant,
    pub reply: std::sync::mpsc::SyncSender<Result<Value, String>>,
}

struct Worker {
    modes: std::sync::mpsc::SyncSender<ModeWork>,
    id: DeviceId,
    view: Arc<Mutex<View>>,
    slot: Slot,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    region: Region,
    orientation: Orientation,
    correction: ColorCorrection,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceSummary {
    pub sensors: Vec<freergb_device_api::SensorReading>,
    pub info: DeviceInfo,
    pub status: DeviceStatus,
    /// Per-device brightness (multiplied with the global brightness).
    pub brightness: f32,
    /// Colour depth: output gamma, 1 = values are sent as they are.
    pub gamma: f32,
    /// Colours matched to those of other devices.
    pub balance: Balance,
    /// Where the device sits on the effect canvas (normalised).
    pub region: Region,
    /// Rotation and mirroring inside that region.
    pub orientation: Orientation,
    /// LEDs placed apart from the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<Block>,
    /// Effects of its own; absent while the device follows the main effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<DeviceEffects>,
    /// Why one of them does not run; those LEDs show the main effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect_error: Option<String>,
    /// Whether someone confirmed this device on real hardware; `null` for virtual
    /// devices and those that OpenRGB drives.
    pub hardware_verified: Option<bool>,
    /// What is wired to the headers of a motherboard, each with its own place.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<crate::mainboard_rgb::PlacedPart>,
    /// The other LEDs of a motherboard with something on its headers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onboard: Option<crate::mainboard_rgb::Onboard>,
    pub leds: usize,
    pub frames: u64,
    /// Frames replaced before the device could take them (device slower than the engine).
    pub dropped: u64,
    pub last_error: Option<String>,
}

fn hardware_verified(info: &DeviceInfo) -> Option<bool> {
    if info.kind == freergb_device_api::DeviceKind::Virtual || crate::openrgb::is_device(&info.id) {
        return None;
    }
    let ids = info.usb_vid.zip(info.usb_pid);
    Some(ids.is_some_and(|(vid, pid)| freergb_device_api::hardware_verified(vid, pid)))
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostics {
    /// Audio capture device while an audio effect runs, or the error.
    pub audio: Option<String>,
    /// Captured monitor while a screen effect runs, or the error.
    pub screen: Option<String>,
    /// Other RGB software currently running; hardware is left alone meanwhile.
    pub conflicts: Vec<&'static str>,
    /// Programs that may also write to lights while freeRGB keeps working.
    pub background_software: Vec<&'static str>,
    /// Hardware stays closed because the computer froze on earlier starts.
    pub hardware_held: bool,
    pub uptime_s: f64,
    pub ticks: u64,
    pub target_fps: u32,
    pub measured_fps: f64,
    pub effect: EffectSpec,
    pub brightness: f32,
    pub devices: usize,
    /// Support tier per motherboard fan control (no readings or identities).
    pub cooling_support: Vec<CoolingSupportEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoolingSupportEntry {
    pub name: String,
    pub tier: String,
    pub register_readback: bool,
    pub software_mode: bool,
    pub held_full: bool,
}

/// Hottest fresh reading per kind of hardware, for effects. Takes the same device
/// list as the custom sensors; limits and distances are not temperatures.
fn temperatures(devices: &Value) -> freergb_core::Temperatures {
    use freergb_control::sensor_sources::{classify, SourceCategory};
    const MAX_AGE_MS: u64 = 10_000;
    let mut all = freergb_core::Temperatures::default();
    for device in devices.as_array().into_iter().flatten() {
        if device["status"] != "Connected" {
            continue;
        }
        let id = device["info"]["id"].as_str().unwrap_or_default();
        let provider = device["provider"].as_str().unwrap_or("device");
        for sensor in device["sensors"].as_array().into_iter().flatten() {
            let name = sensor["name"].as_str().unwrap_or_default();
            let lower = name.to_ascii_lowercase();
            let (Some(celsius), Some("°C" | "C")) =
                (sensor["value"].as_f64(), sensor["unit"].as_str())
            else {
                continue;
            };
            if sensor["age_ms"].as_u64().is_none_or(|age| age > MAX_AGE_MS)
                || ["distance", "critical", "warning", "limit", "resolution"]
                    .iter()
                    .any(|word| lower.contains(word))
            {
                continue;
            }
            let slot = match classify(provider, id, name) {
                SourceCategory::Cpu => &mut all.cpu,
                SourceCategory::Gpu => &mut all.gpu,
                SourceCategory::Liquid => &mut all.liquid,
                SourceCategory::Storage => &mut all.storage,
                _ => continue,
            };
            freergb_core::Temperatures::raise(slot, celsius);
        }
    }
    all
}

/// Pseudo-conflict while the user paused lighting (shown like other conflicts).
pub const PAUSED_BY_USER: &str = "Paused by you";

struct PreviousEffect {
    effect: Box<dyn Effect>,
    spec: EffectSpec,
    start: Instant,
    fault: freergb_effect_host::runtime::Fault,
}

pub struct Engine {
    /// Frames pushed by other programs through the API.
    pub external: crate::external::External,
    /// Open `events.subscribe` connections.
    pub subscribers: Arc<std::sync::atomic::AtomicUsize>,
    /// Those among them that look at the canvas.
    pub canvas_watchers: Arc<std::sync::atomic::AtomicUsize>,
    pub marketplace: Option<Arc<freergb_effect_host::marketplace::Manager>>,
    effect_fault: freergb_effect_host::runtime::Fault,
    activation_error: Option<String>,
    effect_fallback: Option<PreviousEffect>,
    runtime_fallback_error: Option<String>,
    pub cooling_sessions: crate::cooling_sessions::CoolingSessions,
    pub cooling_assignments: crate::cooling_assignments::Assignments,
    pub background: crate::background::Background,
    pub fan_support: crate::fan_support::FanSupport,
    pub cooling_profiles: crate::cooling_profiles::CoolingProfiles,
    pub cooling_service: crate::cooling_service::CoolingService,
    /// Profile channels waiting for their previous job to return.
    profile_pending: Vec<(crate::cooling_sessions::StartRequest, Instant)>,
    pub onboarding: crate::onboarding::Onboarding,
    pub startup: crate::startup_guard::StartupGuard,
    pub mainboard_rgb: crate::mainboard_rgb::MainboardRgb,
    recorded_test_job: Option<u64>,
    pub channel_bindings: crate::channel_bindings::Bindings,
    pub keyboard: crate::keyboard::KeyboardReactive,
    pub device_macros: crate::device_macros::DeviceMacros,
    pub controls: crate::control::Controls,
    pub automation: crate::automation::Automation,
    pub mainboard: crate::mainboard::MainboardProvider,
    /// Off with `--no-hardware`; then no provider can be started later either.
    pub hardware_allowed: bool,
    /// Linux kernel hwmon fan headers (not started on other platforms).
    pub hwmon: crate::hwmon::HwmonProvider,
    /// Unprivileged drive temperatures, apart from the fan reader.
    pub storage_temps: crate::storage_temps::StorageTemps,
    /// GPU fans (NVML); started only with hardware access.
    pub gpu: crate::gpu_cooling::GpuCooling,
    pub cooling_plugins: crate::cooling_plugins::CoolingPlugins,
    sensor_refresh_at: Option<Instant>,
    plugins: std::collections::BTreeMap<String, PluginEntry>,
    /// Hardware module setup service (absent with --no-modules).
    pub modules: Option<Arc<freergb_modules::setup::Manager>>,
    pub openrgb: crate::openrgb::OpenRgb,
    pub network: crate::network::Network,
    pub ram: crate::ram::Ram,
    pub openrgb_server: crate::openrgb_server::OpenRgbServer,
    light_test: Option<(BTreeSet<String>, Instant)>,
    workers: Vec<Worker>,
    spec: EffectSpec,
    effect: Box<dyn Effect>,
    effect_start: Instant,
    canvas: Canvas,
    brightness: f32,
    started: Instant,
    /// User pause of all fan control (`cooling.fans.pause`); not persisted.
    cooling_paused: bool,
    live_cooling: LiveCooling,
    ticks: u64,
    target_fps: u32,
    fps_window: (Instant, u64, f64),
    state_path: Option<PathBuf>,
    /// Per-device brightness by device id (persisted).
    device_brightness: std::collections::BTreeMap<String, f32>,
    device_gamma: std::collections::BTreeMap<String, f32>,
    device_balance: std::collections::BTreeMap<String, Balance>,
    /// When a colour balance last changed.
    compare: Option<Instant>,
    matching: Option<(MatchView, Instant)>,
    /// Per-device canvas regions by device id (persisted).
    device_regions: std::collections::BTreeMap<String, Region>,
    /// Per-device rotation/mirroring by device id (persisted).
    device_orientations: std::collections::BTreeMap<String, Orientation>,
    /// LEDs placed apart from the rest of their device (persisted).
    device_blocks: std::collections::BTreeMap<String, Block>,
    layout_history: crate::layouts::History,
    /// Devices and zones with an effect of their own (persisted).
    device_effects: Assignments,
    /// What `device_effects` comes down to on the present devices.
    shown: Shown,
    /// The distinct effects of `shown` that present devices need.
    running: Vec<Running>,
    /// Captures of the main effect.
    effect_needs: Needs,
    /// Refreshed with the sensors, read by effects.
    temperatures: freergb_effects::TemperatureHandle,
    profiles_dir: Option<PathBuf>,
    retry_interval: Duration,
    conflicts: Vec<&'static str>,
    pub background_software: Vec<&'static str>,
    lighting_paused: bool,
    /// System-audio capture, running only while an audio effect is active.
    audio: Option<freergb_audio::AudioInput>,
    audio_error: Option<String>,
    /// Screen capture, running only while a screen effect is active.
    screen: Option<freergb_screen::ScreenInput>,
    screen_error: Option<String>,
    screen_settings: freergb_screen::CaptureSettings,
    screen_settings_path: Option<PathBuf>,
}

struct PluginEntry {
    manifest: Manifest,
    enabled: bool,
    allowed: bool,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub access: Access,
    pub enabled: bool,
    pub allowed: bool,
    pub status: Option<DeviceStatus>,
    pub last_error: Option<String>,
    pub frames: u64,
}

/// Size of the picture that programs get of the canvas.
pub const CANVAS_VIEW: (usize, usize) = (96, 60);

fn canvas_points() -> impl Iterator<Item = (f32, f32)> {
    let (w, h) = CANVAS_VIEW;
    let middle = |i: usize, count: usize| (i as f32 + 0.5) / count as f32;
    (0..w * h).map(move |i| (middle(i % w, w), middle(i / w, h)))
}

/// Setting for how calm an effect is on parts with few lights.
const CALM_PARTS: &str = "calm_parts";

/// The effects devices show, and what they were worked out from.
#[derive(Default)]
struct Shown {
    main: Option<EffectSpec>,
    own: Assignments,
    /// Devices that never show an effect calmer.
    lively: Vec<String>,
    effects: Assignments,
}

/// Keyboards and the devices beside them show an effect at its liveliest.
fn is_lively(kind: freergb_device_api::DeviceKind) -> bool {
    use freergb_device_api::DeviceKind;
    matches!(
        kind,
        DeviceKind::Keyboard | DeviceKind::Mouse | DeviceKind::Headset
    )
}

/// Ripple colour when an effect's settings switch key ripples on. The effect
/// itself never learns about key presses.
fn key_ripple(values: &std::collections::BTreeMap<String, f64>) -> Option<freergb_core::Rgb> {
    let on = values.get("key_ripple").is_some_and(|v| *v >= 0.5);
    let color = values
        .get("key_ripple_color")
        .map_or(0x00ff_ffff, |v| *v as u32);
    let [_, r, g, b] = color.to_be_bytes();
    on.then_some(freergb_core::Rgb::new(r, g, b))
}

/// Device modules only name their keys.
fn key_map(dev: &dyn RgbDevice) -> std::collections::BTreeMap<u16, usize> {
    let map = dev.key_map();
    if map.is_empty() && dev.info().kind == freergb_device_api::DeviceKind::Keyboard {
        freergb_effects::keyboard::key_map_from_names(dev.layout())
    } else {
        map
    }
}

/// Body of a device worker thread.
fn run_worker(
    mut dev: Box<dyn RgbDevice>,
    view: Arc<Mutex<View>>,
    slot: Slot,
    stop: Arc<AtomicBool>,
    retry_interval: Duration,
    modes: std::sync::mpsc::Receiver<ModeWork>,
) {
    let publish = |dev: &dyn RgbDevice, view: &Mutex<View>, err: Option<Option<String>>| {
        let mut v = guard(view);
        let status = dev.status();
        if v.status != status || v.layout != *dev.layout() {
            v.key_map = key_map(dev);
        }
        v.status = status;
        v.info = dev.info().clone();
        v.sensors = dev.sensors();
        v.sensor_snapshot_at = Instant::now();
        if v.layout != *dev.layout() {
            v.layout = dev.layout().clone();
        }
        if let Some(e) = err {
            v.last_error = e;
        }
    };

    // Exponential back-off: retry_interval, x2, x4 … capped at MAX_RETRY. A
    // hung device then blocks the shared HID gate only rarely.
    let mut failures: u32 = 0;
    // For the log: since when it is away and how often it was asked.
    let mut away = (Instant::now(), 0u32);
    let backoff = |failures: u32| {
        let factor = 1u32 << failures.saturating_sub(1).min(5);
        (retry_interval * factor).min(MAX_RETRY.max(retry_interval))
    };

    // Connect right away; on failure retry after the back-off.
    let mut next_retry = match dev.connect() {
        Ok(()) => {
            publish(dev.as_ref(), &view, Some(None));
            None
        }
        Err(e) => {
            tracing::warn!(device = %dev.info().id, error = %e, "connect failed");
            publish(dev.as_ref(), &view, Some(Some(e.to_string())));
            failures = 1;
            Some(Instant::now() + backoff(failures))
        }
    };

    // Shows in the log when a device cannot keep up, which is not an error.
    let mut pace = (Instant::now(), 0u32, Duration::ZERO);

    while !stop.load(Ordering::SeqCst) {
        let frame = {
            let (lock, cv) = &*slot;
            let mut pending = guard(lock);
            if pending.is_none() {
                pending = cv
                    .wait_timeout(pending, WORKER_POLL)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            pending.take()
        };
        if stop.load(Ordering::SeqCst) {
            break;
        }

        if let Ok(work) = modes.try_recv() {
            let result = if Instant::now() >= work.deadline {
                Err("hardware mode request expired before execution".into())
            } else {
                dev.hardware_mode_command(work.command)
                    .map_err(|e| e.to_string())
            };
            publish(dev.as_ref(), &view, None);
            let _ = work.reply.send(result);
        }

        match dev.status() {
            DeviceStatus::Connected => {
                away = (Instant::now(), 0);
                if let Err(e) = dev.poll() {
                    tracing::warn!(device = %dev.info().id, error = %e, "device check failed");
                    publish(dev.as_ref(), &view, Some(Some(e.to_string())));
                    if e.is_gone() {
                        return;
                    }
                    failures = 1;
                    next_retry = Some(Instant::now() + backoff(failures));
                    continue;
                }
                let Some(frame) = frame else { continue };
                let began = Instant::now();
                let result = dev.push_frame(&frame);
                pace.1 += 1;
                pace.2 = pace.2.max(began.elapsed());
                if pace.0.elapsed() >= Duration::from_secs(30) {
                    if pace.2 >= Duration::from_millis(300) {
                        tracing::info!(device = %dev.info().id, frames = pace.1, seconds = pace.0.elapsed().as_secs(), slowest_ms = pace.2.as_millis() as u64, "slow lighting");
                    }
                    pace = (Instant::now(), 0, Duration::ZERO);
                }
                match result {
                    Ok(()) => {
                        let mut view = guard(&view);
                        view.frames += 1;
                        view.sensors = dev.sensors();
                        view.sensor_snapshot_at = Instant::now();
                    }
                    Err(e) if e.is_gone() => {
                        tracing::info!(device = %dev.info().id, "device unplugged, releasing worker");
                        publish(dev.as_ref(), &view, Some(Some(e.to_string())));
                        return;
                    }
                    Err(e) => {
                        tracing::warn!(device = %dev.info().id, error = %e, "frame failed");
                        failures = 1;
                        next_retry = Some(Instant::now() + backoff(failures));
                        publish(dev.as_ref(), &view, Some(Some(e.to_string())));
                    }
                }
            }
            DeviceStatus::Disconnected | DeviceStatus::Faulted(_) => {
                let due = next_retry.get_or_insert_with(|| Instant::now() + retry_interval);
                if Instant::now() >= *due {
                    let _ = dev.disconnect(None);
                    away.1 += 1;
                    match dev.connect() {
                        Err(e) if e.is_gone() => {
                            tracing::info!(device = %dev.info().id, "device unplugged, releasing worker");
                            publish(dev.as_ref(), &view, Some(Some(e.to_string())));
                            return;
                        }
                        Ok(()) => {
                            tracing::info!(device = %dev.info().id, away_s = away.0.elapsed().as_secs(), tries = away.1, "reconnected");
                            next_retry = None;
                            failures = 0;
                            publish(dev.as_ref(), &view, Some(None));
                        }
                        Err(e) => {
                            // A device that only sleeps is asked again soon.
                            use freergb_device_api::{DeviceError, TransportError};
                            failures = match e {
                                DeviceError::Transport(TransportError::Timeout) => 1,
                                _ => failures.saturating_add(1),
                            };
                            let wait = backoff(failures);
                            tracing::debug!(device = %dev.info().id, error = %e, retry_in_s = wait.as_secs_f32(), "reconnect failed");
                            next_retry = Some(Instant::now() + wait);
                            publish(dev.as_ref(), &view, Some(Some(e.to_string())));
                        }
                    }
                }
            }
        }
    }

    if let Err(e) = dev.disconnect(None) {
        tracing::warn!(device = %dev.info().id, error = %e, "disconnect failed");
    }
    publish(dev.as_ref(), &view, None);
}

impl Engine {
    pub fn new(spec: EffectSpec, target_fps: u32) -> Self {
        let now = Instant::now();
        let mut engine = Self {
            external: Default::default(),
            subscribers: Default::default(),
            canvas_watchers: Default::default(),
            marketplace: None,
            effect_fault: freergb_effect_host::runtime::WasmEffect::fault(),
            activation_error: None,
            effect_fallback: None,
            runtime_fallback_error: None,
            channel_bindings: Default::default(),
            keyboard: Default::default(),
            automation: Default::default(),
            device_macros: Default::default(),
            controls: Default::default(),
            mainboard: Default::default(),
            hardware_allowed: false,
            hwmon: Default::default(),
            storage_temps: Default::default(),
            gpu: Default::default(),
            cooling_plugins: Default::default(),
            cooling_sessions: Default::default(),
            background: Default::default(),
            fan_support: Default::default(),
            cooling_profiles: Default::default(),
            profile_pending: Vec::new(),
            cooling_service: Default::default(),
            onboarding: Default::default(),
            startup: Default::default(),
            mainboard_rgb: Default::default(),
            openrgb: Default::default(),
            network: Default::default(),
            ram: Default::default(),
            openrgb_server: Default::default(),
            cooling_assignments: Default::default(),
            recorded_test_job: None,
            sensor_refresh_at: None,
            plugins: Default::default(),
            modules: None,
            light_test: None,
            workers: Vec::new(),
            effect: spec.build(),
            spec,
            effect_start: now,
            canvas: Canvas::new(CANVAS_W, CANVAS_H),
            brightness: 1.0,
            started: now,
            cooling_paused: false,
            live_cooling: LiveCooling::default(),
            ticks: 0,
            target_fps: target_fps.clamp(1, 240),
            fps_window: (now, 0, 0.0),
            state_path: None,
            device_brightness: Default::default(),
            device_gamma: Default::default(),
            device_balance: Default::default(),
            compare: None,
            matching: None,
            device_regions: Default::default(),
            device_orientations: Default::default(),
            device_blocks: Default::default(),
            layout_history: Default::default(),
            device_effects: Default::default(),
            shown: Shown::default(),
            running: Vec::new(),
            effect_needs: Needs::default(),
            temperatures: Default::default(),
            profiles_dir: None,
            retry_interval: RETRY_INTERVAL,
            conflicts: Vec::new(),
            background_software: Vec::new(),
            lighting_paused: false,
            audio: None,
            audio_error: None,
            screen: None,
            screen_error: None,
            screen_settings: freergb_screen::CaptureSettings::default(),
            screen_settings_path: None,
        };
        if engine.spec.needs_audio() || engine.spec.needs_screen() {
            // Starts the capture the effect needs.
            let spec = engine.spec.clone();
            engine.set_effect(spec);
        }
        engine
    }

    /// Overrides the reconnect back-off (tests use a short one).
    pub fn with_retry_interval(mut self, d: Duration) -> Self {
        self.retry_interval = d;
        self
    }

    pub fn target_fps(&self) -> u32 {
        self.target_fps
    }

    /// User pause (tray/GUI): behaves like a conflicting program, so devices
    /// are handed back to hardware mode and hot-plug leaves them alone.
    pub fn lighting_paused(&self) -> bool {
        self.lighting_paused
    }
    pub fn set_lighting_paused(&mut self, paused: bool) -> usize {
        self.lighting_paused = paused;
        self.persist();
        if paused {
            let released = self.release_hardware()
                + self.remove_devices(|id| {
                    crate::openrgb::is_device(id)
                        || crate::network::is_device(id)
                        || crate::ram::is_device(id)
                });
            let mut conflicts = self.conflicts.clone();
            if !conflicts.contains(&PAUSED_BY_USER) {
                conflicts.push(PAUSED_BY_USER);
            }
            self.conflicts = conflicts;
            released
        } else {
            self.conflicts.retain(|c| *c != PAUSED_BY_USER);
            0
        }
    }

    pub fn conflicts(&self) -> &[&'static str] {
        &self.conflicts
    }

    pub fn set_conflicts(&mut self, c: Vec<&'static str>) {
        self.conflicts = c;
    }

    /// Register an explicit startup allowlist. No executable path comes from IPC.
    pub fn configure_plugins(
        &mut self,
        manifests: Vec<Manifest>,
        hardware: bool,
    ) -> Result<(), String> {
        if !self.plugins.is_empty() {
            return Err("plugins already configured".into());
        }
        if manifests.len() > 16 {
            return Err("at most 16 plugins may be configured".into());
        }
        if manifests
            .iter()
            .filter(|p| p.access == Access::Hardware)
            .count()
            > 1
        {
            return Err("only one hardware plugin is allowed: cross-process HID serialization is unavailable".into());
        }
        let mut entries = std::collections::BTreeMap::new();
        for manifest in manifests {
            manifest.validate().map_err(|e| e.to_string())?;
            let allowed = hardware || manifest.access == Access::Virtual;
            let id = manifest.id.clone();
            if entries
                .insert(
                    id,
                    PluginEntry {
                        manifest,
                        enabled: allowed,
                        allowed,
                        error: None,
                    },
                )
                .is_some()
            {
                return Err("duplicate plugin id".into());
            }
        }
        self.plugins = entries;
        Ok(())
    }

    /// Hardware plugins run exclusively from built-in adapters: the HID gate is
    /// process-local and cannot serialize native plugin I/O.
    pub fn has_hardware_plugins(&self) -> bool {
        self.plugins
            .values()
            .any(|p| p.allowed && p.manifest.access == Access::Hardware)
    }

    pub fn plugins(&self) -> Vec<PluginSummary> {
        let devices = self.devices();
        self.plugins
            .iter()
            .map(|(id, p)| {
                let device = devices.iter().find(|d| d.info.id == p.manifest.device_id());
                PluginSummary {
                    id: id.clone(),
                    name: p.manifest.name.clone(),
                    access: p.manifest.access,
                    enabled: p.enabled,
                    allowed: p.allowed,
                    status: device.map(|d| d.status.clone()),
                    last_error: p
                        .error
                        .clone()
                        .or_else(|| device.and_then(|d| d.last_error.clone())),
                    frames: device.map_or(0, |d| d.frames),
                }
            })
            .collect()
    }

    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) -> Result<(), String> {
        let plugin = self
            .plugins
            .get_mut(id)
            .ok_or("plugin is not in the startup allowlist")?;
        if enabled && !plugin.allowed {
            return Err("hardware plugins disabled by --no-hardware".into());
        }
        plugin.enabled = enabled;
        plugin.error = None;
        let device_id = plugin.manifest.device_id();
        if !enabled {
            if let Some(index) = self.workers.iter().position(|w| w.id == device_id) {
                let mut worker = self.workers.remove(index);
                worker.stop.store(true, Ordering::SeqCst);
                worker.slot.1.notify_one();
                if let Some(handle) = worker.handle.take() {
                    let _ = handle.join();
                }
            }
        }
        Ok(())
    }

    fn sync_plugins(&mut self) {
        let pending: Vec<_> = self
            .plugins
            .values()
            .filter(|p| {
                p.enabled
                    && (p.manifest.access == Access::Virtual || self.conflicts.is_empty())
                    && !self.has_device(&p.manifest.device_id())
            })
            .map(|p| p.manifest.clone())
            .collect();
        for manifest in pending {
            let id = manifest.id.clone();
            match ProcessDevice::new(manifest) {
                Ok(device) => self.add_device(Box::new(device)),
                Err(error) => {
                    tracing::warn!(%error, "plugin configuration unavailable");
                    if let Some(plugin) = self.plugins.get_mut(&id) {
                        plugin.enabled = false;
                        plugin.error = Some(error.to_string());
                    }
                }
            }
        }
    }

    /// Stops and removes every real (`hid:`) device; each worker hands its
    /// device back to hardware mode first. Virtual devices stay. The next
    /// hot-plug scan without conflicts adds the hardware again.
    pub fn release_hardware(&mut self) -> usize {
        let (hw, keep): (Vec<Worker>, Vec<Worker>) = std::mem::take(&mut self.workers)
            .into_iter()
            .partition(|w| {
                w.id.0.starts_with("hid:")
                    || w.id.0.starts_with("module:")
                    || (w.id.0.starts_with("plugin:")
                        && guard(&w.view).info.kind != freergb_device_api::DeviceKind::Virtual)
            });
        self.workers = keep;
        let n = hw.len();
        for w in &hw {
            w.stop.store(true, Ordering::SeqCst);
            w.slot.1.notify_one();
        }
        for mut w in hw {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
        n
    }

    /// Drops workers that have finished (device unplugged), so a hot-plug scan
    /// can add the device again with a fresh handle. Returns how many.
    pub fn prune_finished(&mut self) -> usize {
        let before = self.workers.len();
        self.workers.retain_mut(|w| {
            let done = w.handle.as_ref().is_some_and(JoinHandle::is_finished);
            if done {
                if let Some(h) = w.handle.take() {
                    let _ = h.join();
                }
                tracing::info!(device = %w.id, "removed unplugged device");
            }
            !done
        });
        before - self.workers.len()
    }

    /// Stops and removes the workers whose id satisfies `select`; each hands
    /// its device back first. Returns how many were removed.
    pub fn remove_devices(&mut self, select: impl Fn(&DeviceId) -> bool) -> usize {
        let (gone, keep): (Vec<Worker>, Vec<Worker>) = std::mem::take(&mut self.workers)
            .into_iter()
            .partition(|w| select(&w.id));
        self.workers = keep;
        for w in &gone {
            w.stop.store(true, Ordering::SeqCst);
            w.slot.1.notify_one();
        }
        let n = gone.len();
        for mut w in gone {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
        n
    }

    /// Lets the given devices glow once, softly, for [`LIGHT_TEST`]. The
    /// running effect continues underneath and takes over again afterwards,
    /// so the previous lighting is restored exactly.
    pub fn start_light_test(&mut self, ids: Vec<String>) -> Result<(), String> {
        if ids.is_empty()
            || ids
                .iter()
                .any(|id| !self.workers.iter().any(|w| &w.id.0 == id))
        {
            return Err("light test needs connected devices".into());
        }
        self.light_test = Some((ids.into_iter().collect(), Instant::now()));
        Ok(())
    }

    /// Remaining light test time in seconds, if one runs.
    pub fn light_test_remaining(&self) -> Option<f64> {
        self.light_test
            .as_ref()
            .and_then(|(_, at)| LIGHT_TEST.checked_sub(at.elapsed()))
            .map(|d| d.as_secs_f64())
    }

    pub fn device_ids(&self) -> Vec<DeviceId> {
        self.workers.iter().map(|w| w.id.clone()).collect()
    }

    pub fn has_device(&self, id: &DeviceId) -> bool {
        self.workers.iter().any(|w| &w.id == id)
    }

    /// Clones only the bounded control sender; the worker retains device ownership.
    pub(crate) fn hardware_mode_sender(
        &self,
        id: &str,
    ) -> Option<std::sync::mpsc::SyncSender<ModeWork>> {
        self.workers
            .iter()
            .find(|w| w.id.0 == id)
            .map(|w| w.modes.clone())
    }

    /// Adds a device that a scan has opened, unless lighting was paused while it
    /// was being opened: nothing would let go of it again. Returns whether it did.
    pub fn add_scanned(&mut self, dev: Box<dyn RgbDevice>) -> bool {
        if self.lighting_paused {
            return false;
        }
        self.add_device(dev);
        true
    }

    /// Hands the device to its own worker thread, which connects and retries.
    pub fn add_device(&mut self, dev: Box<dyn RgbDevice>) {
        let (mode_tx, mode_rx) = std::sync::mpsc::sync_channel(1);
        let id = dev.info().id.clone();
        let id_str = id.0.clone();
        tracing::info!(device = %id, name = %dev.info().name, "device added");
        let view = Arc::new(Mutex::new(View {
            key_map: key_map(dev.as_ref()),
            sensors: Vec::new(),
            sensor_snapshot_at: Instant::now(),
            info: dev.info().clone(),
            status: DeviceStatus::Disconnected,
            layout: dev.layout().clone(),
            frames: 0,
            dropped: 0,
            last_error: None,
            shown: None,
        }));
        let slot: Slot = Arc::new((Mutex::new(None), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (view, slot, stop, retry) = (
                view.clone(),
                slot.clone(),
                stop.clone(),
                self.retry_interval,
            );
            std::thread::Builder::new()
                .name(format!("dev-{id}"))
                .spawn(move || run_worker(dev, view, slot, stop, retry, mode_rx))
                .expect("spawn device worker")
        };
        self.workers.push(Worker {
            modes: mode_tx,
            id,
            view,
            slot,
            stop,
            handle: Some(handle),
            region: self
                .device_regions
                .get(&id_str)
                .copied()
                .unwrap_or(Region::FULL),
            orientation: self
                .device_orientations
                .get(&id_str)
                .copied()
                .unwrap_or_default(),
            correction: ColorCorrection {
                brightness: self.device_brightness.get(&id_str).copied().unwrap_or(1.0),
                gamma: self.gamma_of(&id_str),
                ..ColorCorrection::default()
            },
        });
    }

    /// Restores effect and brightness from `path` and saves every later change
    /// there.
    pub fn with_state_file(mut self, path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            crate::settings_files::repair(parent);
            let file = parent.join("screen-capture.json");
            if let Some(settings) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| {
                    serde_json::from_str::<freergb_screen::CaptureSettings>(&text).ok()
                })
                .filter(|settings| settings.validate().is_ok())
            {
                self.screen_settings = settings;
            }
            self.screen_settings_path = Some(file);
            self.controls =
                crate::control::Controls::default().with_file(parent.join("control.json"));
            self.device_macros = std::mem::take(&mut self.device_macros)
                .with_file(parent.join("device-macros.json"));
            self.keyboard =
                std::mem::take(&mut self.keyboard).with_file(parent.join("keyboard-reactive.json"));
            self.channel_bindings = std::mem::take(&mut self.channel_bindings)
                .with_file(parent.join("cooling-channel-bindings.json"));
            self.background = std::mem::take(&mut self.background)
                .with_file(parent.join("cooling-background.json"));
            self.fan_support = std::mem::take(&mut self.fan_support)
                .with_file(parent.join("cooling-fan-support.json"));
            self.cooling_profiles = std::mem::take(&mut self.cooling_profiles)
                .with_file(parent.join("cooling-profiles.json"));
            self.cooling_service = std::mem::take(&mut self.cooling_service)
                .with_file(parent.join("cooling-service.json"));
            self.onboarding =
                std::mem::take(&mut self.onboarding).with_file(parent.join("onboarding.json"));
            self.cooling_assignments = std::mem::take(&mut self.cooling_assignments)
                .with_file(parent.join("cooling-assignments.json"));
            self.mainboard_rgb = std::mem::take(&mut self.mainboard_rgb)
                .with_file(parent.join("mainboard-rgb.json"));
            self.openrgb = std::mem::take(&mut self.openrgb).with_file(parent.join("openrgb.json"));
            self.openrgb_server = std::mem::take(&mut self.openrgb_server)
                .with_file(parent.join("openrgb-server.json"));
            self.automation =
                std::mem::take(&mut self.automation).with_directory(parent.to_path_buf());
            self.network = std::mem::take(&mut self.network).with_file(parent.join("network.json"));
        }
        let s = state::load(&path);
        self.set_effect(s.effect);
        self.brightness = s.brightness.clamp(0.0, 1.0);
        self.device_brightness = s.device_brightness;
        self.device_gamma = s.device_gamma;
        self.device_balance = s.device_balance;
        self.device_regions = s.device_regions;
        self.device_orientations = s.device_orientations;
        self.device_blocks = s.device_blocks;
        self.device_effects = self.moved_all(s.device_effects);
        self.lighting_paused = s.lighting_paused;
        self.profiles_dir = crate::profiles::dir_for_state(&path);
        self.state_path = Some(path);
        self
    }

    /// Directory for named profiles; `None` when state persistence is off.
    pub fn profiles_dir(&self) -> Option<&std::path::Path> {
        self.profiles_dir.as_deref()
    }

    /// Directory for named layouts (`layouts/` next to profiles).
    pub fn layouts_dir(&self) -> Option<PathBuf> {
        self.profiles_dir
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|d| d.join("layouts"))
    }

    /// Directory of the effect editor's library (`effects/` next to profiles).
    pub fn custom_effects_dir(&self) -> Option<std::path::PathBuf> {
        self.profiles_dir
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|d| d.join("effects"))
    }

    /// Uses `dir` for named profiles (tests, or a custom location).
    pub fn with_profiles_dir(mut self, dir: PathBuf) -> Self {
        self.profiles_dir = Some(dir);
        self
    }

    pub fn current_state(&self) -> state::State {
        state::State {
            effect: self.spec.clone(),
            brightness: self.brightness,
            device_brightness: self.device_brightness.clone(),
            device_gamma: self.device_gamma.clone(),
            device_balance: self.device_balance.clone(),
            device_regions: self.device_regions.clone(),
            device_orientations: self.device_orientations.clone(),
            device_blocks: self.device_blocks.clone(),
            device_effects: self.device_effects.clone(),
            lighting_paused: self.lighting_paused,
        }
    }

    /// Applies a saved state (effects, brightness, placement) and persists it.
    pub fn apply_state(&mut self, s: state::State) {
        self.brightness = s.brightness.clamp(0.0, 1.0);
        self.device_brightness = s.device_brightness;
        self.device_gamma = s.device_gamma;
        self.device_balance = s.device_balance;
        let gammas: Vec<f32> = self
            .workers
            .iter()
            .map(|w| self.gamma_of(&w.id.0))
            .collect();
        for (w, gamma) in self.workers.iter_mut().zip(gammas) {
            w.correction.brightness = self.device_brightness.get(&w.id.0).copied().unwrap_or(1.0);
            w.correction.gamma = gamma;
        }
        self.apply_placement(s.device_regions, s.device_orientations, s.device_blocks);
        self.device_effects = self.moved_all(s.device_effects);
        self.running.retain(|r| r.error().is_none());
        self.set_effect(s.effect);
    }

    /// The current placement of every device, as stored in a named layout.
    pub fn current_placement(&self) -> crate::layouts::Placement {
        crate::layouts::Placement {
            regions: self.device_regions.clone(),
            orientations: self.device_orientations.clone(),
            blocks: self.device_blocks.clone(),
            headers: self.mainboard_rgb.settings().controllers.clone(),
            parts: Default::default(),
        }
    }

    /// Replaces all placements; devices not listed cover the whole canvas,
    /// unrotated. The caller validates the regions and persists.
    fn apply_placement(
        &mut self,
        regions: std::collections::BTreeMap<String, Region>,
        orientations: std::collections::BTreeMap<String, Orientation>,
        blocks: std::collections::BTreeMap<String, Block>,
    ) {
        for w in &mut self.workers {
            w.region = regions.get(&w.id.0).copied().unwrap_or(Region::FULL);
            w.orientation = orientations.get(&w.id.0).copied().unwrap_or_default();
        }
        self.device_regions = regions;
        self.device_orientations = orientations;
        self.device_blocks = blocks;
    }

    /// Switches to a named layout and persists it.
    pub fn load_placement(&mut self, p: crate::layouts::Placement) {
        let ids: Vec<String> = self.workers.iter().map(|w| w.id.0.clone()).collect();
        let boards: Vec<String> = ids
            .iter()
            .filter_map(|id| crate::mainboard_rgb::device_key(id))
            .collect();
        let p = p.resolved(&ids);
        self.apply_placement(p.regions, p.orientations, p.blocks);
        match self.mainboard_rgb.set_headers(&p.headers, &boards) {
            // Reopened by the next scan with the new LED counts.
            Ok(true) => {
                self.remove_devices(|id| crate::mainboard_rgb::device_key(&id.0).is_some());
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "taking over the headers failed"),
        }
        if let Err(error) = self.mainboard_rgb.set_places(&p.parts) {
            tracing::warn!(%error, "placing the parts of the motherboard failed");
        }
        self.persist();
    }

    /// Keeps the placement as it is now, to go back to from the next change.
    pub fn remember_placement(&mut self, loading: bool) {
        let now = self.current_placement();
        self.layout_history.push(now, loading);
    }

    pub fn can_undo_placement(&self) -> bool {
        self.layout_history.is_useful(&self.current_placement())
    }

    /// Goes back to how the devices were placed. Returns `false` if nothing
    /// was changed.
    pub fn undo_placement(&mut self) -> bool {
        let now = self.current_placement();
        let Some(before) = self.layout_history.pop(&now) else {
            return false;
        };
        self.load_placement(before);
        true
    }

    /// New header settings stay when a change of the layout is undone.
    pub fn keep_headers(&mut self) {
        self.layout_history.keep_headers();
    }

    /// Places some LEDs of a device apart from the rest, or with `None` together
    /// again. `region` is the place of the rest.
    pub fn split_device(
        &mut self,
        id: &str,
        region: Region,
        block: Option<Block>,
    ) -> Result<(), String> {
        let w = self.workers.iter_mut().find(|w| w.id.0 == id);
        let w = w.ok_or_else(|| format!("no device with id {id:?}"))?;
        if crate::mainboard_rgb::device_key(id).is_some() {
            return Err("the parts of a motherboard have places of their own".into());
        }
        if let Some(block) = &block {
            let (apart, rest) = block.divide(guard(&w.view).layout.len());
            if apart.len() != block.leds.len() || apart.is_empty() || rest.is_empty() {
                return Err("leds must be some of the LEDs of the device, each once".into());
            }
        }
        w.region = region;
        self.device_regions.insert(id.to_owned(), region);
        match block {
            Some(block) => self.device_blocks.insert(id.to_owned(), block),
            None => self.device_blocks.remove(id),
        };
        self.persist();
        Ok(())
    }

    /// Moves or turns the LEDs that are placed apart. Returns `false` if there
    /// are none.
    pub fn place_block(
        &mut self,
        id: &str,
        region: Option<Region>,
        orientation: Option<Orientation>,
    ) -> bool {
        let Some(block) = self.device_blocks.get_mut(id) else {
            return false;
        };
        block.region = region.unwrap_or(block.region);
        block.orientation = orientation.unwrap_or(block.orientation);
        self.persist();
        true
    }

    /// Where the LEDs of a device lie on the canvas.
    fn led_places(&self, w: &Worker, layout: &LedLayout) -> Vec<(f32, f32)> {
        let block = self.device_blocks.get(&w.id.0);
        freergb_core::led_places(layout, w.region, w.orientation, block)
    }

    /// Turns/mirrors one device inside its region. Returns `false` if no such
    /// device.
    pub fn set_device_orientation(&mut self, id: &str, orientation: Orientation) -> bool {
        let Some(w) = self.workers.iter_mut().find(|w| w.id.0 == id) else {
            return false;
        };
        w.orientation = orientation;
        if orientation == Orientation::default() {
            self.device_orientations.remove(id);
        } else {
            self.device_orientations.insert(id.to_owned(), orientation);
        }
        self.persist();
        true
    }

    fn persist(&self) {
        if let Some(path) = &self.state_path {
            let s = self.current_state();
            if let Err(e) = state::save(path, &s) {
                tracing::warn!(path = %path.display(), error = %e, "saving state failed");
            }
        }
    }

    /// Captures the effect reads. Packages declare theirs in their metadata.
    fn needs_of(&self, spec: &EffectSpec) -> Needs {
        use freergb_effect_host::inputs::Permission;
        match (spec, &self.marketplace) {
            (
                EffectSpec::Marketplace {
                    id,
                    version,
                    parameters,
                },
                Some(manager),
            ) => {
                let permissions = manager.permissions(id, version);
                let values = manager.values(id, version, parameters).unwrap_or_default();
                Needs {
                    audio: permissions.contains(&Permission::Audio),
                    screen: permissions.contains(&Permission::Screen),
                    ripple: key_ripple(&values),
                }
            }
            _ => Needs {
                audio: spec.needs_audio(),
                screen: spec.needs_screen(),
                ripple: None,
            },
        }
    }

    /// Colour of the key ripples of the effect that covers a device.
    fn ripple_on(&self, device: &str) -> Option<freergb_core::Rgb> {
        let own = self
            .shown
            .effects
            .get(device)
            .and_then(|d| d.effect.as_ref())
            .and_then(|spec| self.running.iter().find(|r| r.spec == *spec))
            .filter(|r| r.error().is_none());
        own.map_or(self.effect_needs, |r| r.needs()).ripple
    }

    /// Start time that lets a package go on where it is when only its settings
    /// change. `speed` scales the time, so the time changes with it.
    fn carried_start(
        &self,
        (old, start): (&EffectSpec, Instant),
        new: &EffectSpec,
    ) -> Option<Instant> {
        let manager = self.marketplace.as_ref()?;
        let read = |spec: &EffectSpec| match spec {
            EffectSpec::Marketplace {
                id,
                version,
                parameters,
            } => {
                let values = manager.values(id, version, parameters).ok()?;
                Some((id.clone(), values.get("speed").copied().unwrap_or(1.0)))
            }
            _ => None,
        };
        let ((old_id, old_speed), (new_id, new_speed)) = (read(old)?, read(new)?);
        if old_id != new_id || old_speed <= 0.0 || new_speed <= 0.0 {
            return None;
        }
        let now = Instant::now();
        let seconds = now.saturating_duration_since(start).as_secs_f64() * old_speed / new_speed;
        now.checked_sub(Duration::try_from_secs_f64(seconds).ok()?)
    }

    /// The same for the effect of a device or zone.
    fn carried_running(&self, new: &EffectSpec) -> Option<Instant> {
        self.running
            .iter()
            .filter(|r| r.error().is_none())
            .find_map(|r| self.carried_start((&r.spec, r.start()?), new))
    }

    /// Captures needed by the main effect and the running device effects.
    fn needs(&self) -> Needs {
        self.running
            .iter()
            .fold(self.effect_needs, |all, r| all.and(r.needs()))
    }

    /// Starts and stops the captures to match [`Self::needs`] and hands the
    /// result to every running effect.
    fn connect_inputs(&mut self) {
        let needs = self.needs();
        let context = freergb_effects::EffectContext {
            audio: self.audio_handle(needs.audio),
            screen: self.screen_handle(needs.screen),
            temperatures: Some(self.temperatures.clone()),
        };
        self.effect.connect(&context);
        for r in &mut self.running {
            r.connect(&context);
        }
    }

    /// Ends captures whose last effect stopped by itself.
    fn stop_unused_captures(&mut self) {
        let needs = self.needs();
        if (self.audio.is_some() && !needs.audio) || (self.screen.is_some() && !needs.screen) {
            self.connect_inputs();
        }
    }

    fn audio_handle(&mut self, needed: bool) -> Option<freergb_effects::AudioHandle> {
        if !needed {
            if self.audio.take().is_some() {
                tracing::info!("audio capture stopped (no audio effect active)");
            }
            self.audio_error = None;
            return None;
        }
        if self.audio.is_none() {
            match freergb_audio::AudioInput::start_system_audio() {
                Ok(a) => {
                    tracing::info!(device = %a.device_name(), "audio capture started for audio effect");
                    self.audio = Some(a);
                    self.audio_error = None;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "audio capture unavailable, audio effect stays dark");
                    self.audio_error = Some(e.to_string());
                }
            }
        }
        self.audio.as_ref().map(freergb_audio::AudioInput::shared)
    }

    fn screen_handle(&mut self, needed: bool) -> Option<freergb_effects::ScreenHandle> {
        if !needed {
            if self.screen.take().is_some() {
                tracing::info!("screen capture stopped (no screen effect active)");
            }
            self.screen_error = None;
            return None;
        }
        if self.screen.is_none() {
            match freergb_screen::ScreenInput::start(&self.screen_settings) {
                Ok(s) => {
                    tracing::info!(monitor = %s.monitor_name(), "screen capture started for screen effect");
                    self.screen = Some(s);
                    self.screen_error = None;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "screen capture unavailable, screen effect stays dark");
                    self.screen_error = Some(e.to_string());
                }
            }
        }
        self.screen
            .as_ref()
            .map(freergb_screen::ScreenInput::shared)
    }

    pub fn screen_settings(&self) -> &freergb_screen::CaptureSettings {
        &self.screen_settings
    }

    /// Saves what to capture and restarts a running capture with it.
    pub fn set_screen_settings(
        &mut self,
        settings: freergb_screen::CaptureSettings,
    ) -> Result<(), String> {
        settings.validate()?;
        if let Some(path) = &self.screen_settings_path {
            let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
            std::fs::write(path, text).map_err(|e| format!("cannot save settings ({e})"))?;
        }
        if self.screen_settings == settings {
            return Ok(());
        }
        self.screen_settings = settings;
        self.screen = None;
        self.screen_error = None;
        if self.needs().screen {
            self.connect_inputs();
        }
        Ok(())
    }

    pub fn runtime_error_code(&self) -> Option<&'static str> {
        if self.activation_error.is_some() {
            Some("FX_ACTIVATION_FAILED")
        } else if self.runtime_fallback_error.is_some()
            || self
                .effect_fault
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
        {
            Some("FX_RUNTIME_FAULT")
        } else {
            None
        }
    }

    pub fn runtime_error(&self) -> Option<String> {
        self.activation_error
            .clone()
            .or_else(|| self.runtime_fallback_error.clone())
            .or_else(|| {
                self.effect_fault
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            })
    }

    /// Starts an installed effect package; `None` for built-in effects.
    /// Settings saved with a version of a package that is gone move to the
    /// installed one, so an update keeps them.
    fn moved(&self, mut spec: EffectSpec) -> EffectSpec {
        if let (
            EffectSpec::Marketplace {
                id,
                version,
                parameters,
            },
            Some(manager),
        ) = (&mut spec, &self.marketplace)
        {
            if let Some(usable) = manager.usable_version(id, version, parameters) {
                *version = usable;
            }
        }
        spec
    }

    fn moved_all(&self, mut assignments: Assignments) -> Assignments {
        for device in assignments.values_mut() {
            let zones = device.zones.iter_mut().map(|z| &mut z.effect);
            for spec in device.effect.iter_mut().chain(zones) {
                *spec = self.moved(spec.clone());
            }
        }
        assignments
    }

    fn load_package(
        &self,
        spec: &EffectSpec,
        fault: &freergb_effect_host::runtime::Fault,
    ) -> Result<Option<Box<dyn Effect>>, String> {
        let EffectSpec::Marketplace {
            id,
            version,
            parameters,
        } = spec
        else {
            return Ok(None);
        };
        let manager = self
            .marketplace
            .as_ref()
            .ok_or("Marketplace is unavailable")?;
        Ok(Some(Box::new(manager.load(
            id,
            version,
            parameters,
            fault.clone(),
        )?)))
    }

    pub fn device_effects(&self) -> &Assignments {
        &self.device_effects
    }

    /// Zones the LED names of a device suggest. `None` if no such device.
    pub fn suggested_zones(&self, id: &str) -> Option<Vec<device_effects::ZoneLeds>> {
        self.workers.iter().find(|w| w.id.0 == id).map(|w| {
            let mut layout = guard(&w.view).layout.clone();
            for part in self.parts_of(id, &layout) {
                let leds = part.start..part.start + usize::from(part.spec.leds);
                for led in &mut layout.leds[leds] {
                    led.name = format!("{}: LED", part.spec.name);
                }
            }
            device_effects::suggest_zones(&layout)
        })
    }

    fn parts_of(&self, id: &str, layout: &LedLayout) -> Vec<crate::mainboard_rgb::PlacedPart> {
        crate::mainboard_rgb::device_key(id)
            .map(|key| self.mainboard_rgb.parts(&key, layout))
            .unwrap_or_default()
    }

    /// Gives a device or one of its zones an effect of its own, or takes it
    /// away. Nothing changes when this fails.
    pub fn set_device_effect(
        &mut self,
        mut change: device_effects::Change,
    ) -> Result<(), device_effects::SetError> {
        use device_effects::SetError;
        change.effect = change.effect.map(|spec| self.moved(spec));
        let Some(w) = self.workers.iter().find(|w| w.id.0 == change.id) else {
            return Err(SetError::NotFound(format!(
                "no device with id {:?}",
                change.id
            )));
        };
        let id = change.id.clone();
        let spec = change.effect.clone();
        let next = {
            let view = guard(&w.view);
            device_effects::changed(&self.device_effects, change, &view.layout)?
        };
        // Start a package before acknowledging it: it may be missing or broken.
        let mut started = None;
        let lively = is_lively(guard(&w.view).info.kind);
        if let Some(spec) = spec {
            let spec = lively
                .then(|| self.without_calm(&spec))
                .flatten()
                .unwrap_or(spec);
            if !self
                .running
                .iter()
                .any(|r| r.spec == spec && r.error().is_none())
            {
                let fault = freergb_effect_host::runtime::WasmEffect::fault();
                if let Some(effect) = self.load_package(&spec, &fault).map_err(SetError::Failed)? {
                    let needs = self.needs_of(&spec);
                    let start = self.carried_running(&spec);
                    started = Some(
                        Running::new(spec, effect, needs, fault, Canvas::new(CANVAS_W, CANVAS_H))
                            .resumed(start),
                    );
                }
            }
        }
        self.store_device_effects(next)?;
        // As with the main effect, a chosen effect replaces a program's colours.
        self.openrgb_server.release_device(&id);
        tracing::debug!(device = %id, "device effect changed");
        self.running.extend(started);
        Ok(())
    }

    /// Returns one device, or all of them, to the main effect.
    pub fn clear_device_effects(
        &mut self,
        id: Option<&str>,
    ) -> Result<usize, device_effects::SetError> {
        let mut next = self.device_effects.clone();
        match id {
            Some(id) => {
                next.remove(id);
            }
            None => next.clear(),
        }
        let cleared = self.device_effects.len() - next.len();
        if cleared > 0 {
            self.store_device_effects(next)?;
        }
        match id {
            Some(id) => self.openrgb_server.release_device(id),
            None => self.openrgb_server.release(),
        }
        Ok(cleared)
    }

    fn store_device_effects(&mut self, next: Assignments) -> Result<(), device_effects::SetError> {
        if let Some(path) = &self.state_path {
            let mut state = self.current_state();
            state.device_effects = next.clone();
            state::save(path, &state).map_err(|e| {
                device_effects::SetError::Failed(format!(
                    "Effect was not changed: cannot save state ({e})"
                ))
            })?;
        }
        self.device_effects = next;
        // Effects that failed get another chance.
        self.running.retain(|r| r.error().is_none());
        Ok(())
    }

    /// The effect as lively devices show it, if its settings make it calmer.
    fn without_calm(&self, spec: &EffectSpec) -> Option<EffectSpec> {
        let EffectSpec::Marketplace {
            id,
            version,
            parameters,
        } = spec
        else {
            return None;
        };
        let manager = self.marketplace.as_ref()?;
        let values = manager.values(id, version, parameters).ok()?;
        values.get(CALM_PARTS).filter(|calm| **calm > 0.0)?;
        let mut parameters = parameters.clone();
        parameters.insert(CALM_PARTS.into(), 0.0);
        Some(EffectSpec::Marketplace {
            id: id.clone(),
            version: version.clone(),
            parameters,
        })
    }

    /// Works out what the devices show, when anything about it changed.
    fn update_shown(&mut self) {
        let lively: Vec<String> = self
            .workers
            .iter()
            .filter(|w| is_lively(guard(&w.view).info.kind))
            .map(|w| w.id.0.clone())
            .collect();
        if self.shown.main.as_ref() == Some(&self.spec)
            && self.shown.own == self.device_effects
            && self.shown.lively == lively
        {
            return;
        }
        let mut effects = self.device_effects.clone();
        let main = self.without_calm(&self.spec);
        for id in &lively {
            if let Some(own) = effects.get_mut(id) {
                let zones = own.zones.iter_mut().map(|z| &mut z.effect);
                for spec in own.effect.iter_mut().chain(zones) {
                    if let Some(next) = self.without_calm(spec) {
                        *spec = next;
                    }
                }
            }
            if let Some(main) = &main {
                let own = effects.entry(id.clone()).or_default();
                if own.effect.is_none() {
                    own.effect = Some(main.clone());
                    own.span = device_effects::Span::Canvas;
                }
            }
        }
        self.shown = Shown {
            main: Some(self.spec.clone()),
            own: self.device_effects.clone(),
            lively,
            effects,
        };
    }

    /// Matches `running` to what the present devices need.
    fn sync_device_effects(&mut self) {
        self.update_shown();
        if self.shown.effects.is_empty() && self.running.is_empty() {
            return;
        }
        let wanted = device_effects::distinct(
            self.workers
                .iter()
                .filter_map(|w| self.shown.effects.get(&w.id.0)),
        );
        let missing: Vec<EffectSpec> = wanted
            .iter()
            .filter(|spec| !self.running.iter().any(|r| r.spec == ***spec))
            .map(|spec| (*spec).clone())
            .collect();
        let main = self.without_calm(&self.spec);
        let starts: Vec<_> = missing
            .iter()
            .map(|spec| {
                // In step with the main effect it is a version of.
                let start = (main.as_ref() == Some(spec)).then_some(self.effect_start);
                start.or_else(|| self.carried_running(spec))
            })
            .collect();
        let before = self.running.len();
        self.running.retain(|r| wanted.contains(&&r.spec));
        if missing.is_empty()
            && self.running.len() == before
            && self.running.iter().all(Running::connected)
        {
            return;
        }
        for (spec, start) in missing.into_iter().zip(starts) {
            let fault = freergb_effect_host::runtime::WasmEffect::fault();
            let effect = match self.load_package(&spec, &fault) {
                Ok(effect) => effect.unwrap_or_else(|| spec.build()),
                Err(error) => {
                    tracing::warn!(%error, "device effect unavailable, showing the main effect");
                    *guard(&fault) = Some(error);
                    spec.build()
                }
            };
            let needs = self.needs_of(&spec);
            self.running.push(
                Running::new(spec, effect, needs, fault, Canvas::new(CANVAS_W, CANVAS_H))
                    .resumed(start),
            );
        }
        // With the new effects listed, this starts exactly the captures needed.
        self.connect_inputs();
    }

    /// Renders the device effects and returns, per worker, where each LED gets
    /// its colour (`None` = the whole device shows the main effect).
    fn render_device_effects(&mut self, now: Instant) -> Vec<Option<device_effects::Plan>> {
        self.sync_device_effects();
        if self.running.is_empty() {
            return Vec::new();
        }
        let plans: Vec<_> = self
            .workers
            .iter()
            .map(|w| {
                let assigned = self.shown.effects.get(&w.id.0)?;
                let view = guard(&w.view);
                (view.status == DeviceStatus::Connected).then(|| {
                    device_effects::Plan::new(
                        assigned,
                        &self.running,
                        &view.layout,
                        &self.led_places(w, &view.layout),
                        w.orientation,
                    )
                })
            })
            .collect();
        let watched = (self.canvas_watchers.load(Ordering::Relaxed) > 0)
            .then(|| self.without_calm(&self.spec))
            .flatten();
        for (index, r) in self.running.iter_mut().enumerate() {
            // Headers with a region of their own sample further positions.
            let full = self.workers.iter().zip(&plans).any(|(w, plan)| {
                crate::mainboard_rgb::device_key(&w.id.0).is_some()
                    && plan.as_ref().is_some_and(|p| p.uses(index))
            });
            let positions = plans.iter().flatten().flat_map(|p| p.positions(index));
            let seen = (watched.as_ref() == Some(&r.spec)).then(canvas_points);
            let positions = positions.chain(seen.into_iter().flatten());
            r.render(now, (!full).then(|| positions.collect()));
        }
        plans
    }

    pub fn try_set_effect(&mut self, spec: EffectSpec) -> Result<(), String> {
        spec.validate()?;
        let spec = self.moved(spec);
        let fault = freergb_effect_host::runtime::WasmEffect::fault();
        let prepared = self.load_package(&spec, &fault)?;
        // Do not acknowledge an activation that cannot survive restart.
        if let Some(path) = &self.state_path {
            let mut state = self.current_state();
            state.effect = spec.clone();
            state::save(path, &state)
                .map_err(|e| format!("Effect was not activated: cannot save state ({e})"))?;
        }
        self.effect_needs = self.needs_of(&spec);
        let start = self.carried_start((&self.spec, self.effect_start), &spec);
        let next = prepared.unwrap_or_else(|| spec.build());
        let previous = std::mem::replace(&mut self.effect, next);
        self.effect_fallback = if matches!(spec, EffectSpec::Marketplace { .. }) {
            Some(PreviousEffect {
                effect: previous,
                spec: self.spec.clone(),
                start: self.effect_start,
                fault: self.effect_fault.clone(),
            })
        } else {
            None
        };
        self.runtime_fallback_error = None;
        self.effect_fault = fault;
        self.activation_error = None;
        self.spec = spec;
        self.effect_start = start.unwrap_or_else(Instant::now);
        self.connect_inputs();
        // Choosing an effect takes back what OpenRGB programs had coloured.
        self.openrgb_server.release();
        Ok(())
    }

    pub fn set_effect(&mut self, spec: EffectSpec) {
        if let Err(error) = self.try_set_effect(spec) {
            tracing::warn!(%error, "effect activation failed");
            // A failed selection must not fault the still-running guest.
            self.activation_error = Some(error);
        }
    }

    pub fn effect(&self) -> &EffectSpec {
        &self.spec
    }

    /// Places one device on the canvas. Returns `false` if no such device;
    /// the caller validates the region.
    pub fn set_device_region(&mut self, id: &str, region: Region) -> bool {
        let Some(w) = self.workers.iter_mut().find(|w| w.id.0 == id) else {
            return false;
        };
        w.region = region;
        self.device_regions.insert(id.to_owned(), region);
        self.persist();
        true
    }

    /// Sets one device's brightness (0..=2, above 1 lifts dark colours). Returns `false` if no such device.
    pub fn set_device_brightness(&mut self, id: &str, b: f32) -> bool {
        let b = b.clamp(0.0, MAX_BOOST);
        let Some(w) = self.workers.iter_mut().find(|w| w.id.0 == id) else {
            return false;
        };
        w.correction.brightness = b;
        self.device_brightness.insert(id.to_owned(), b);
        self.persist();
        true
    }

    /// Colour depth of a device: the user's value, or colours as they are.
    fn gamma_of(&self, id: &str) -> f32 {
        self.device_gamma.get(id).copied().unwrap_or(1.0)
    }

    fn balance_of(&self, id: &str) -> Balance {
        self.device_balance.get(id).copied().unwrap_or_default()
    }

    /// Sets one device's colour depth. Returns `false` if no such device.
    pub fn set_device_gamma(&mut self, id: &str, gamma: f32) -> bool {
        let Some(w) = self.workers.iter_mut().find(|w| w.id.0 == id) else {
            return false;
        };
        let gamma = gamma.clamp(state::MIN_GAMMA, state::MAX_GAMMA);
        w.correction.gamma = gamma;
        self.device_gamma.insert(id.to_owned(), gamma);
        self.persist();
        true
    }

    /// Matches the colours of one device to those of the others. Returns `false`
    /// if no such device.
    pub fn set_device_balance(&mut self, id: &str, balance: Balance) -> bool {
        if !self.workers.iter().any(|w| w.id.0 == id) {
            return false;
        }
        if balance == Balance::default() {
            self.device_balance.remove(id);
        } else {
            self.device_balance.insert(id.to_owned(), balance);
        }
        self.persist();
        true
    }

    /// Shows one steady colour everywhere, on one device or header with a balance
    /// that is not saved. `None` returns to the effect.
    pub fn match_colors(&mut self, view: Option<MatchView>) -> Result<(), String> {
        let header = match &view {
            Some(MatchView {
                target: MatchTarget::Device(id),
                ..
            }) => {
                if !self.workers.iter().any(|w| w.id.0 == *id) {
                    return Err(format!("no device with id {id:?}"));
                }
                None
            }
            Some(MatchView {
                target: MatchTarget::Header { key, header },
                balance,
                color,
                ..
            }) => Some(crate::mainboard_rgb::Matching {
                key: key.clone(),
                header: *header,
                balance: *balance,
                color: *color,
            }),
            None => None,
        };
        self.mainboard_rgb.set_matching(header)?;
        self.matching = view.map(|v| (v, Instant::now()));
        Ok(())
    }

    /// Shows the same steady purple on every device for a moment, so that the
    /// brightness of one can be matched to the others.
    pub fn compare_colors(&mut self) {
        self.compare = Some(Instant::now());
    }

    pub fn set_brightness(&mut self, b: f32) {
        self.brightness = b.clamp(0.0, 1.0);
        self.persist();
    }

    /// Renders one frame at `now` and offers it to every connected device.
    /// Never blocks on device I/O.
    pub fn tick(&mut self, now: Instant) {
        self.cooling_service.health.beat();
        self.record_channel_test();
        let ripple = self.workers.iter().any(|w| {
            let keyboard = {
                let view = guard(&w.view);
                view.status == DeviceStatus::Connected && !view.key_map.is_empty()
            };
            keyboard && self.ripple_on(&w.id.0).is_some()
        });
        let has_keyboard = self.conflicts.is_empty()
            && self.workers.iter().any(|w| {
                let view = guard(&w.view);
                view.status == DeviceStatus::Connected
                    && view.info.kind == freergb_device_api::DeviceKind::Keyboard
                    && !view.key_map.is_empty()
                    && (self.keyboard.config.devices.contains(&w.id.0)
                        || self.device_macros.enabled
                        || self.ripple_on(&w.id.0).is_some())
            });
        self.keyboard.macro_capture = self.device_macros.enabled;
        self.keyboard.ripple = ripple;
        let events = self.keyboard.tick(has_keyboard);
        if !self.conflicts.is_empty() {
            self.device_macros.disable();
        }
        if self.device_macros.enabled && !events.is_empty() {
            let devices = self.keyboard_reactive()["devices"].clone();
            let macros = self
                .controls
                .call("macros.list", &serde_json::Value::Null)
                .unwrap_or_default();
            for event in events {
                if let Some(name) = self.device_macros.dispatch(&event, now, &devices, &macros) {
                    if let Err(error) = self
                        .controls
                        .call("macros.run", &serde_json::json!({"name":name}))
                    {
                        tracing::warn!("Device macro was refused: {error}");
                    }
                }
            }
        }
        if self
            .sensor_refresh_at
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
        {
            self.sensor_refresh_at = Some(now);
            let mut devices = serde_json::json!(self.devices());
            // LHM (CPU/GPU/board/storage) and Linux hwmon (k10temp, coretemp,
            // amdgpu, nvme, drivetemp, SuperIO) all feed curves and custom sensors.
            for entry in self
                .mainboard
                .sensors()
                .into_iter()
                .chain(self.hwmon.sensors())
                .chain(self.storage_temps.sensors())
                .chain(self.gpu.temps.sensors())
                .chain(self.cooling_plugins.sensors())
            {
                devices.as_array_mut().unwrap().push(serde_json::json!({
                    "status":"Connected", "provider":entry.provider, "info":{"id":entry.device_id,"name":entry.device_name}, "sensors":[entry.sensor]
                }));
            }
            *guard(&self.temperatures) = temperatures(&devices);
            self.controls.refresh_sensors(&devices);
            self.gpu.tick(&self.controls.composite_feed, now);
            self.cooling_plugins
                .feed(&self.controls.composite_feed, now);
        }
        if let Some(step) = self.controls.tick(now) {
            use freergb_control::MacroStep;
            match step {
                MacroStep::Color { color } => self.set_effect(EffectSpec::Solid { color }),
                MacroStep::Brightness { value } => self.set_brightness(value),
                MacroStep::Effect { effect } => self.set_effect(effect),
                MacroStep::Text { .. }
                | MacroStep::Key { .. }
                | MacroStep::Chord { .. }
                | MacroStep::KeyDown { .. }
                | MacroStep::KeyUp { .. } => {
                    if let Err(error) = self.controls.execute_input(&step) {
                        self.controls.fail(error);
                    }
                }
                MacroStep::Delay { .. } => {}
            }
        }
        self.sync_plugins();
        self.effect.render(
            now.saturating_duration_since(self.effect_start),
            &mut self.canvas,
        );
        if matches!(self.spec, EffectSpec::Marketplace { .. })
            && self
                .effect_fault
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
        {
            let error = self
                .effect_fault
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let previous = self.effect_fallback.take().unwrap_or_else(|| {
                let spec = EffectSpec::Solid {
                    color: freergb_core::Rgb::BLACK,
                };
                PreviousEffect {
                    effect: spec.build(),
                    spec,
                    start: now,
                    fault: freergb_effect_host::runtime::WasmEffect::fault(),
                }
            });
            self.effect = previous.effect;
            self.spec = previous.spec;
            self.effect_start = previous.start;
            self.runtime_fallback_error = error;
            self.activation_error = None;
            self.effect_fault = previous.fault;
            self.effect_needs = self.needs_of(&self.spec);
            self.connect_inputs();
            self.effect.render(
                now.saturating_duration_since(self.effect_start),
                &mut self.canvas,
            );
            if self
                .effect_fault
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
            {
                // The saved previous package may also have been removed/disabled.
                self.spec = EffectSpec::Solid {
                    color: freergb_core::Rgb::BLACK,
                };
                self.effect = self.spec.build();
                self.effect_needs = Needs::default();
                self.effect_fault = freergb_effect_host::runtime::WasmEffect::fault();
                self.canvas.fill(freergb_core::Rgb::BLACK);
            }
            self.persist();
        }
        let plans = self.render_device_effects(now);
        self.stop_unused_captures();
        let brightness = self.brightness;
        if self
            .light_test
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= LIGHT_TEST)
        {
            self.light_test = None;
        }
        if (self.matching.as_ref()).is_some_and(|(_, at)| at.elapsed() > MATCH_TIME) {
            let _ = self.match_colors(None);
        }
        let test_color = self.light_test.as_ref().map(|(ids, at)| {
            let t = now.saturating_duration_since(*at).as_secs_f32() / LIGHT_TEST.as_secs_f32();
            let level = (std::f32::consts::PI * t).sin().powi(2);
            let v = (level * 255.0).round() as u8;
            (ids, freergb_core::Rgb { r: v, g: v, b: v })
        });

        let comparing = self.compare.is_some_and(|t| t.elapsed() < COMPARE_TIME);
        let matching = self.matching.as_ref().map(|(view, _)| view);
        self.external.expire(now);
        let watched = self.subscribers.load(Ordering::Relaxed) > 0;
        for (index, w) in self.workers.iter().enumerate() {
            let (layout, key_map) = {
                let v = guard(&w.view);
                if v.status != DeviceStatus::Connected {
                    continue;
                }
                (v.layout.clone(), v.key_map.clone())
            };
            let corr = ColorCorrection {
                brightness: w.correction.brightness * brightness,
                ..w.correction
            };
            // Some controllers discover their layout on the worker's first
            // connect. Do not queue an empty frame using the pre-discovery view.
            if layout.is_empty() {
                continue;
            }
            let places = self.led_places(w, &layout);
            let mut frame = self.canvas.sample_places(&places);
            let plan = plans.get(index).and_then(Option::as_ref);
            // Colours that come from elsewhere are not taken from the canvas.
            let mut foreign = false;
            if let Some(plan) = plan {
                plan.apply(&self.running, &mut frame);
            }
            // Pushed frames also win over a device's own effects.
            if let Some(pushed) = self.external.frame(&w.id.0, &places) {
                frame = pushed;
                foreign = true;
            }
            if let Some(color) = self.ripple_on(&w.id.0).filter(|_| !foreign) {
                self.keyboard
                    .apply_ripples(color, &key_map, &layout, &mut frame);
            }
            self.keyboard.apply(&w.id.0, &key_map, &mut frame);
            if let Some((ids, color)) = &test_color {
                if ids.contains(&w.id.0) {
                    frame = Frame::solid(layout.len(), *color);
                    foreign = true;
                }
            }
            // Colours from an OpenRGB program replace the effect; brightness
            // and header settings still apply.
            if test_color
                .as_ref()
                .is_none_or(|(ids, _)| !ids.contains(&w.id.0))
            {
                if let Some(colors) = self.openrgb_server.colors(&w.id.0, layout.len()) {
                    frame = Frame::from_colors(colors.to_vec());
                    foreign = true;
                }
            }
            if comparing {
                frame = Frame::solid(layout.len(), COMPARE);
                foreign = true;
            }
            let matched = matching.is_some_and(|m| m.target.is_device(&w.id.0));
            if let Some(m) = matching {
                // The depth of the device comes after this and dims as well.
                let others = m.color.scaled(m.others.powf(1.0 / corr.gamma.max(0.01)));
                let color = if matched { m.color } else { others };
                frame = Frame::solid(layout.len(), color);
                foreign = true;
                // The headers of a motherboard are matched one by one.
                if let Some(key) = crate::mainboard_rgb::device_key(&w.id.0).filter(|_| matched) {
                    self.mainboard_rgb
                        .fill_headers(&key, &layout, &mut frame, others);
                }
            }
            if let Some(key) = crate::mainboard_rgb::device_key(&w.id.0) {
                self.mainboard_rgb.apply(
                    &key,
                    &layout,
                    (w.region, w.orientation),
                    |led, x, y| match plan {
                        _ if foreign => None,
                        Some(plan) => plan.sample(led, x, y, &self.running, &self.canvas),
                        None => Some(self.canvas.sample(x, y)),
                    },
                    &mut frame,
                );
            }
            // Matching compares what the lights do, not how bright they are set.
            let brightness = if matching.is_some() {
                1.0
            } else {
                corr.brightness
            };
            // Gain and gamma make the lights look like this, they do not
            // change the look.
            if watched {
                guard(&w.view).shown = Some(frame.corrected(&ColorCorrection {
                    brightness,
                    ..ColorCorrection::default()
                }));
            }
            let mut frame = frame.corrected(&ColorCorrection { brightness, ..corr });
            let balance = match matching {
                Some(m) if matched => m.balance,
                _ => self.balance_of(&w.id.0),
            };
            if let Some(key) = crate::mainboard_rgb::device_key(&w.id.0) {
                self.mainboard_rgb
                    .balance(&key, &layout, balance, &mut frame);
            } else if balance != Balance::default() {
                for color in frame.colors_mut() {
                    *color = balance.apply(*color);
                }
            }
            let (lock, cv) = &*w.slot;
            if guard(lock).replace(frame).is_some() {
                guard(&w.view).dropped += 1;
            }
            cv.notify_one();
        }

        self.ticks += 1;
        let (since, ticks_then, _) = self.fps_window;
        let elapsed = now.saturating_duration_since(since);
        if elapsed >= Duration::from_secs(1) {
            let fps = (self.ticks - ticks_then) as f64 / elapsed.as_secs_f64();
            self.fps_window = (now, self.ticks, fps);
        }
    }

    /// The main effect at [`canvas_points`], and as lively devices show it if
    /// that differs.
    pub fn shown_canvas(&self) -> (Vec<freergb_core::Rgb>, Option<Vec<freergb_core::Rgb>>) {
        let look = |canvas: &Canvas| canvas_points().map(|(x, y)| canvas.sample(x, y)).collect();
        let lively = self.without_calm(&self.spec);
        let lively = lively.and_then(|spec| self.running.iter().find(|r| r.spec == spec));
        let lively = lively.filter(|r| r.error().is_none());
        (look(&self.canvas), lively.map(|r| look(&r.canvas)))
    }

    /// Colours last sent to each connected device (after brightness).
    pub fn shown_frames(&self) -> Vec<(String, Frame)> {
        self.workers
            .iter()
            .filter_map(|w| {
                let v = guard(&w.view);
                (v.status == DeviceStatus::Connected)
                    .then(|| v.shown.clone())
                    .flatten()
                    .map(|frame| (w.id.0.clone(), frame))
            })
            .collect()
    }

    /// Where a device's LEDs are, for previews and `frames.push`.
    pub fn device_layout(&self, id: &str) -> Option<LedLayout> {
        self.workers
            .iter()
            .find(|w| w.id.0 == id)
            .map(|w| guard(&w.view).layout.clone())
    }

    pub fn brightness(&self) -> f32 {
        self.brightness
    }

    pub fn mainboard_rgb_view(&self) -> Value {
        let mut view = self.mainboard_rgb.view();
        let mut fixed = serde_json::Map::new();
        for w in &self.workers {
            if w.id.0.starts_with("module:msi-motherboard:") {
                if let Some(key) = crate::mainboard_rgb::device_key(&w.id.0) {
                    fixed.insert(
                        key,
                        json!(crate::mainboard_rgb::fixed_headers(&guard(&w.view).layout)),
                    );
                }
            }
        }
        view["fixed_headers"] = json!(fixed);
        view
    }

    /// Connected devices with LEDs, as the OpenRGB server offers them.
    pub(crate) fn lit_devices(&self) -> Vec<(DeviceInfo, LedLayout)> {
        self.workers
            .iter()
            .filter_map(|w| {
                let v = guard(&w.view);
                (v.status == DeviceStatus::Connected && !v.layout.is_empty())
                    .then(|| (v.info.clone(), v.layout.clone()))
            })
            .collect()
    }

    /// What the running effect shows on a device, before any correction.
    pub(crate) fn effect_colors(&self, id: &str) -> Option<Vec<freergb_core::Rgb>> {
        let w = self.workers.iter().find(|w| w.id.0 == id)?;
        let layout = guard(&w.view).layout.clone();
        Some(
            self.canvas
                .sample_places(&self.led_places(w, &layout))
                .colors()
                .to_vec(),
        )
    }

    pub fn devices(&self) -> Vec<DeviceSummary> {
        self.workers
            .iter()
            .map(|w| {
                let v = guard(&w.view);
                DeviceSummary {
                    sensors: v
                        .sensors
                        .iter()
                        .cloned()
                        .map(|mut sensor| {
                            sensor.age_ms = sensor.age_ms.saturating_add(
                                v.sensor_snapshot_at
                                    .elapsed()
                                    .as_millis()
                                    .min(u128::from(u64::MAX))
                                    as u64,
                            );
                            sensor
                        })
                        .collect(),
                    info: v.info.clone(),
                    status: v.status.clone(),
                    brightness: w.correction.brightness,
                    gamma: w.correction.gamma,
                    balance: self.balance_of(&w.id.0),
                    region: w.region,
                    orientation: w.orientation,
                    block: self.device_blocks.get(&w.id.0).cloned(),
                    effects: self.device_effects.get(&w.id.0).cloned(),
                    effect_error: self
                        .shown
                        .effects
                        .get(&w.id.0)
                        .and_then(|d| device_effects::first_error(d, &self.running)),
                    hardware_verified: hardware_verified(&v.info),
                    parts: self.parts_of(&w.id.0, &v.layout),
                    onboard: crate::mainboard_rgb::device_key(&w.id.0)
                        .and_then(|key| self.mainboard_rgb.onboard(&key, &v.layout, w.region)),
                    leds: v.layout.len(),
                    frames: v.frames,
                    dropped: v.dropped,
                    last_error: v.last_error.clone(),
                }
            })
            .collect()
    }

    pub fn device_macro_call(
        &mut self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let devices = self.keyboard_reactive()["devices"].clone();
        let macros = self
            .controls
            .call("macros.list", &serde_json::Value::Null)?;
        match method {
            "macros.device_keys.get" => Ok(
                serde_json::json!({"bindings":self.device_macros.bindings,"enabled":self.device_macros.enabled,"devices":devices,"physical_identity_pending":true}),
            ),
            "macros.device_keys.save" => {
                let bindings = serde_json::from_value(params["bindings"].clone())
                    .map_err(|e| e.to_string())?;
                self.device_macros.save(bindings, &devices, &macros)?;
                Ok(serde_json::json!(true))
            }
            "macros.device_keys.enable" => {
                let enabled = params["enabled"]
                    .as_bool()
                    .ok_or("expected enabled boolean")?;
                self.device_macros.disable();
                if enabled {
                    crate::device_macros::DeviceMacros::validate(
                        &self.device_macros.bindings,
                        &devices,
                        &macros,
                    )?;
                    if !self.keyboard.capture_allowed {
                        return Err("device input disabled in no-hardware mode".into());
                    }
                    self.device_macros.enabled = true;
                }
                Ok(serde_json::json!(true))
            }
            _ => Err("unknown device macro method".into()),
        }
    }

    pub fn keyboard_reactive(&self) -> serde_json::Value {
        let devices: Vec<_> = self.workers.iter().filter_map(|worker| {
            let view = guard(&worker.view);
            (view.info.kind == freergb_device_api::DeviceKind::Keyboard).then(|| serde_json::json!({
                "id":worker.id.0,"name":view.info.name,"connected":view.status == DeviceStatus::Connected,
                "keys":view.key_map,"layout":view.layout,
            }))
        }).collect();
        serde_json::json!({"config":self.keyboard.config,"status":self.keyboard.status(),"devices":devices})
    }

    /// Resolve the support tier and user evidence for a native control id from
    /// the protected inventory and bindings (never from the GUI request).
    /// Current hardware identity of a native control for assignment checks.
    pub fn cooling_identity(
        &self,
        control_id: &str,
    ) -> Option<crate::cooling_assignments::Identity> {
        let channels = self.mainboard.channels();
        crate::cooling_assignments::identity_of(control_id, &channels, |id| {
            self.channel_bindings.binding(id)
        })
    }

    /// Translates `mode:"rpm"` into a duty from this channel's current
    /// calibration or channel-test measurements (recomputed on every start).
    /// Also attaches the map for closed-loop targets, converts RPM resonance
    /// ranges to duty and adds the stored stall duty to output shaping.
    fn resolve_rpm_target(
        &self,
        request: &mut crate::cooling_sessions::StartRequest,
    ) -> Result<(), String> {
        if let Some(shaping) = request.shaping.as_mut() {
            let identity = self.channel_identity(&request.control_id);
            if let Some(identity) = &identity {
                shaping.stall_percent = self.fan_support.thresholds(identity).0.map(f32::from);
            }
            if shaping
                .avoid
                .iter()
                .any(|r| r.unit == freergb_control::shaping::AvoidUnit::Rpm)
            {
                let identity = identity
                    .ok_or("Unknown channel identity; RPM ranges need a measured channel")?;
                let map = self.fan_support.rpm_map(&identity)?;
                shaping.resolve_rpm(|rpm| map.duty_for(rpm))?;
            }
        }
        if request.mode != "rpm" {
            return Ok(());
        }
        let target = request.target_rpm.ok_or("mode=rpm requires target_rpm")?;
        let identity = self
            .channel_identity(&request.control_id)
            .ok_or("Unknown channel identity; RPM targets need a measured channel")?;
        let map = self.fan_support.rpm_map(&identity)?;
        let duty = map.duty_for(target as f32)?;
        if request.closed_loop {
            request.rpm_map = Some(map);
        }
        request.rpm_duty = Some(duty.ceil().clamp(0.0, 100.0) as u8);
        Ok(())
    }

    /// Starts a live cooling job through the normal policy and remembers
    /// continuous assignments for the next daemon start.
    pub fn start_cooling(
        &mut self,
        mut request: crate::cooling_sessions::StartRequest,
    ) -> Result<u64, String> {
        if self.cooling_paused {
            return Err("Fan control is paused".into());
        }
        request.composite_feed = Some(self.controls.composite_feed.clone());
        // Remember what the user asked for (RPM ranges stay RPM), not the resolution.
        let asked = request.clone();
        self.resolve_rpm_target(&mut request)?;
        let policy = self.cooling_policy(&request.control_id)?;
        if request.mode == "composite"
            && !request
                .composite_output
                .as_deref()
                .is_some_and(|o| self.controls.has_composite_output(o))
        {
            return Err(
                "Choose a saved composite curve (Cooling → Advanced → Composite curves)".into(),
            );
        }
        let remembered = crate::cooling_assignments::persistable(&request)
            .then(|| (asked, self.cooling_identity(&request.control_id)));
        let job = self.cooling_sessions.start(request, &policy)?;
        if let Some((request, Some(identity))) = remembered {
            self.cooling_assignments.remember(request, identity);
        }
        Ok(job)
    }

    /// Pauses the live sessions and plugin channels, or resumes the ones that
    /// ran before the pause. The other backends have their own pause.
    pub fn set_cooling_paused(&mut self, paused: bool) {
        self.cooling_plugins.set_paused(paused);
        if self.cooling_paused == paused {
            return;
        }
        self.cooling_paused = paused;
        if paused {
            if self.live_cooling.restart_at.is_none() {
                self.live_cooling.running = self.active_controls();
            }
            if let Err(error) = self.cooling_sessions.stop_all() {
                tracing::warn!(%error, "cooling sessions not paused completely");
            }
        } else {
            self.live_cooling.restart(Instant::now());
        }
    }

    fn active_controls(&self) -> BTreeSet<String> {
        self.cooling_sessions
            .active()
            .into_iter()
            .filter_map(|j| j.control_id)
            .collect()
    }

    /// Resumes remembered assignments once the channel inventory is known, and
    /// again after a suspend or pause ended them (called every second).
    pub fn resume_cooling(&mut self) {
        if self.cooling_paused {
            return;
        }
        let active = self.active_controls();
        let ended = self.live_cooling.step(active, Instant::now());
        self.cooling_assignments.resume_again(ended);
        self.start_pending_profile_channels();
        if !self.cooling_sessions.status().available {
            if self.cooling_service.boot_pending() {
                self.cooling_service
                    .finish_boot(json!({"state": "unavailable"}));
            }
            return;
        }
        if self.cooling_service.boot_pending() {
            let action = crate::cooling_service::boot_action(
                &self.cooling_service.config,
                &self.cooling_profiles.names(),
            );
            if let crate::cooling_service::BootAction::ActivateProfile(name) = action {
                let ready = !self.mainboard.channels().is_empty();
                if !ready && self.started.elapsed() < Duration::from_secs(60) {
                    return;
                }
                // The boot profile replaces the remembered assignments.
                self.cooling_assignments.skip_resume();
                let outcome = match self.activate_profile(&name) {
                    Ok(result) => json!({"state": "profile", "result": result}),
                    Err(error) => {
                        tracing::warn!(%error, name, "boot profile not applied");
                        json!({"state": "failed", "profile": name, "error": error})
                    }
                };
                self.cooling_service.finish_boot(outcome);
                return;
            }
        }
        let ready = !self.mainboard.channels().is_empty();
        let identities: std::collections::BTreeMap<_, _> = self
            .cooling_assignments
            .control_ids()
            .into_iter()
            .filter_map(|id| self.cooling_identity(&id).map(|i| (id, i)))
            .collect();
        let requests = self
            .cooling_assignments
            .take_resumable(|id| identities.get(id).cloned(), ready);
        let mut resumed = Vec::new();
        for mut request in requests {
            request.origin = Some("resume");
            request.composite_feed = Some(self.controls.composite_feed.clone());
            let control = request.control_id.clone();
            let result = self
                .resolve_rpm_target(&mut request)
                .and_then(|()| self.cooling_policy(&control))
                .and_then(|policy| self.cooling_sessions.start(request, &policy));
            match result {
                Ok(job) => {
                    tracing::info!(job, control, "resumed cooling assignment");
                    resumed.push(control);
                }
                Err(error) => {
                    tracing::warn!(%error, control, "cooling assignment not resumed");
                    self.cooling_assignments.flag(&control, error);
                }
            }
        }
        if self.cooling_service.boot_pending() && !self.cooling_assignments.resume_pending() {
            self.cooling_service
                .finish_boot(json!({"state": "resumed", "started": resumed}));
        }
    }

    pub fn cooling_policy(
        &self,
        control_id: &str,
    ) -> Result<crate::cooling_sessions::SessionPolicy, String> {
        use freergb_control::fan_support::{ChannelEvidence, SupportTier};
        // Every fan write (sessions, tests, background, profiles) passes here.
        self.onboarding.require_safety()?;
        let channels = self.mainboard.channels();
        let Some(channel) = channels
            .iter()
            .find(|c| c.kind == "control" && c.sensor_id == control_id)
        else {
            // Unknown to the cached inventory: the protected worker still checks
            // the identity; legacy rules (verified readback required) apply.
            return Ok(crate::cooling_sessions::SessionPolicy::legacy());
        };
        let capability = match channel.support.as_ref() {
            // Older protected services report no support: verified-only as before.
            None => SupportTier::Verified,
            Some(support) if support.software_mode => {
                return Err("This channel is already in software mode (another tool controls it); freeRGB will not take it over".into())
            }
            Some(support) if support.held_full => {
                return Err("This channel is held at 100% after a worker crash; restart Windows to return it to firmware first".into())
            }
            Some(support) if support.tier == "verified" => SupportTier::Verified,
            Some(_) => SupportTier::LhmSupported,
        };
        let identity = self.channel_identity(control_id);
        let unlock = identity.as_ref().and_then(|i| self.fan_support.unlock(i));
        Ok(crate::cooling_sessions::SessionPolicy {
            capability,
            evidence: ChannelEvidence {
                role: self.channel_bindings.role(&channel.id),
                test_passed: identity
                    .as_ref()
                    .is_some_and(|i| self.fan_support.passed_test(i).is_some()),
                unlocked: unlock.is_some(),
                pump_confirmed: unlock.is_some_and(|u| u.pump_confirmed),
            },
        })
    }

    /// Board/firmware/channel identity of a native control, if the protected
    /// inventory reports the board.
    pub fn channel_identity(
        &self,
        control_id: &str,
    ) -> Option<crate::fan_support::ChannelIdentity> {
        let board = self.mainboard.summary().board;
        self.mainboard
            .channels()
            .iter()
            .find(|c| c.kind == "control" && c.sensor_id == control_id)
            .and_then(|c| crate::fan_support::ChannelIdentity::of(board.as_ref(), c))
    }

    /// Tested duty/RPM pairs of a passed channel test for this exact identity.
    pub fn plausibility(&self, control_id: &str) -> Option<crate::background::Plausibility> {
        let identity = self.channel_identity(control_id)?;
        self.fan_support
            .passed_test(&identity)
            .map(|t| t.tested.iter().map(|d| (d.duty_percent, d.rpm)).collect())
    }

    /// Unlock (or confirm pump control for) a channel after the typed confirmation.
    pub fn unlock_channel(
        &mut self,
        control_id: &str,
        typed: &str,
        pump: bool,
    ) -> Result<(), String> {
        self.onboarding.require_safety()?;
        let channels = self.mainboard.channels();
        let channel = channels
            .iter()
            .find(|c| c.kind == "control" && c.sensor_id == control_id && c.control_available)
            .ok_or("Unknown or uncontrollable channel")?;
        if channel.support.as_ref().is_some_and(|s| s.software_mode) {
            return Err(
                "This channel is already in software mode (another tool); it cannot be unlocked"
                    .into(),
            );
        }
        let identity = self.channel_identity(control_id).ok_or(
            "The protected service reports no board identity; update the mainboard service",
        )?;
        if pump {
            if self.channel_bindings.role(&channel.id)
                != Some(freergb_control::channels::ChannelRole::Pump)
            {
                return Err("Pump confirmation applies only to channels bound as pump".into());
            }
            self.fan_support.confirm_pump(&identity, typed)
        } else {
            self.fan_support
                .unlock_channel(identity, &channel.name, typed)
        }
    }

    /// Validate every channel of a cooling profile under the current policy
    /// (tier, test, unlock) and hand it to the protected service (UAC). Unlike a
    /// revocation re-apply, a channel that is no longer permitted fails the
    /// activation instead of being dropped silently.
    /// Current complete configuration as a profile (background curves, live
    /// assignments, composite curve set, sensor graph).
    pub fn capture_profile(&mut self) -> Result<crate::cooling_profiles::CoolingProfile, String> {
        let background: crate::background::BackgroundRequest =
            serde_json::from_value(self.background.view()["saved"].clone())
                .map_err(|e| e.to_string())?;
        let curve_set =
            serde_json::from_value(self.controls.call("cooling.curve_set.get", &Value::Null)?)
                .map_err(|e| e.to_string())?;
        let sensors =
            serde_json::from_value(self.controls.call("cooling.sensors.get", &Value::Null)?)
                .map_err(|e| e.to_string())?;
        Ok(crate::cooling_profiles::CoolingProfile {
            channels: background.channels,
            assignments: Some(self.cooling_assignments.requests()),
            curve_set: Some(curve_set),
            sensors: Some(sensors),
        })
    }

    fn import_inventory(&self) -> crate::fancontrol_import::Inventory {
        let channels = self.mainboard.channels();
        let controls = channels
            .iter()
            .filter(|c| c.kind == "control" && c.control_available);
        crate::fancontrol_import::Inventory {
            pumps: controls
                .clone()
                .filter(|c| {
                    self.channel_bindings.role(&c.id)
                        == Some(freergb_control::channels::ChannelRole::Pump)
                })
                .map(|c| c.sensor_id.clone())
                .collect(),
            controls: controls
                .map(|c| (c.sensor_id.clone(), c.name.clone()))
                .collect(),
            temperatures: self
                .mainboard
                .sensors()
                .into_iter()
                .filter(|s| s.sensor.id.contains("/temperature/"))
                .map(|s| (s.sensor.id, s.device_id))
                .collect(),
        }
    }

    pub fn preview_fancontrol(
        &self,
        document: &str,
    ) -> Result<crate::fancontrol_import::Preview, String> {
        crate::fancontrol_import::preview(document, &self.import_inventory())
    }

    /// Saves the confirmed fans of a FanControl file as a new cooling profile.
    /// Nothing is activated; running channels, background curves and the
    /// composite set stay as they are and are carried into the profile.
    pub fn import_fancontrol(
        &mut self,
        document: &str,
        name: &str,
        fans: &[crate::fancontrol_import::Confirmation],
        temperatures: &std::collections::BTreeMap<String, String>,
    ) -> Result<Value, String> {
        // A name something already refers to could start without the user.
        if self.cooling_profiles.get(name).is_some()
            || self.cooling_service.config.boot_profile.as_deref() == Some(name)
            || self.automation.refers_to_cooling(name)
        {
            return Err("This profile name is already in use; choose a new one".into());
        }
        let mut profile = self.capture_profile()?;
        let mut set = profile.curve_set.take().unwrap_or_default();
        let converted = crate::fancontrol_import::convert(
            document,
            fans,
            temperatures,
            &self.import_inventory(),
            set.nodes.keys().cloned().collect(),
        )?;
        if converted.assignments.is_empty() {
            return Ok(json!({
                "name": null, "imported": [], "skipped": converted.skipped,
                "notes": converted.notes, "unknown": converted.unknown, "not_ready": [],
            }));
        }
        // Say now what activation would refuse.
        let mut not_ready = Vec::new();
        for request in &converted.assignments {
            let result = self
                .cooling_policy(&request.control_id)
                .and_then(|policy| request.clone().plan(&policy).map(|_| ()));
            if let Err(reason) = result {
                not_ready.push(json!({"control_id": request.control_id, "reason": reason}));
            }
        }
        let imported: Vec<_> = converted
            .assignments
            .iter()
            .map(|a| a.control_id.clone())
            .collect();
        set.nodes.extend(converted.nodes.nodes);
        profile.curve_set = Some(set);
        let mut assignments = profile.assignments.take().unwrap_or_default();
        assignments.retain(|a| !imported.contains(&a.control_id));
        assignments.extend(converted.assignments);
        profile.assignments = Some(assignments);
        self.cooling_profiles.save(name, profile)?;
        Ok(json!({
            "name": name, "imported": imported, "skipped": converted.skipped,
            "notes": converted.notes, "unknown": converted.unknown, "not_ready": not_ready,
        }))
    }

    /// Switches to a saved profile. Every channel passes the normal policy
    /// before anything changes; live channels outside the profile return to
    /// firmware, unchanged ones keep running; background curves go to the
    /// protected service (UAC) only when they differ from the saved set.
    pub fn activate_profile(&mut self, name: &str) -> Result<Value, String> {
        let profile = self
            .cooling_profiles
            .get(name)
            .cloned()
            .ok_or("Unknown cooling profile")?;
        profile.validate()?;
        let mut entries = Vec::new();
        for channel in &profile.channels {
            let policy = self.cooling_policy(&channel.control_id)?;
            let bands = self.plausibility(&channel.control_id);
            entries.push(
                crate::background::protected_entry(channel, &policy, bands.as_ref())
                    .map_err(|e| format!("{}: {e}", channel.control_id))?,
            );
        }
        for request in profile.assignments.iter().flatten() {
            let mut checked = request.clone();
            self.resolve_rpm_target(&mut checked)?;
            let policy = self.cooling_policy(&request.control_id)?;
            checked
                .plan(&policy)
                .map_err(|e| format!("{}: {e}", request.control_id))?;
        }
        if let Some(graph) = &profile.sensors {
            self.controls
                .call("cooling.sensors.save", &json!({ "graph": graph }))?;
        }
        if let Some(set) = &profile.curve_set {
            self.controls
                .call("cooling.curve_set.save", &json!({ "set": set }))?;
        }
        let mut started = Vec::new();
        let mut restarting = Vec::new();
        if let Some(assignments) = &profile.assignments {
            let wanted: std::collections::BTreeMap<_, _> = assignments
                .iter()
                .map(|a| (a.control_id.clone(), a))
                .collect();
            let current: std::collections::BTreeMap<_, _> = self
                .cooling_assignments
                .requests()
                .into_iter()
                .map(|a| (a.control_id.clone(), a))
                .collect();
            self.profile_pending.clear();
            let mut busy = BTreeSet::new();
            for job in self.cooling_sessions.active() {
                let (Some(id), Some(control)) = (job.job_id, job.control_id) else {
                    continue;
                };
                let unchanged = matches!(
                    (wanted.get(&control), current.get(&control)),
                    (Some(want), Some(have)) if same_request(want, have)
                );
                busy.insert(control.clone());
                if unchanged {
                    continue;
                }
                self.cooling_sessions.stop(id)?;
                self.cooling_assignments.forget(&control);
                if let Some(want) = wanted.get(&control) {
                    restarting.push(control.clone());
                    self.profile_pending.push(((*want).clone(), Instant::now()));
                }
            }
            for request in assignments {
                if busy.contains(&request.control_id) {
                    continue;
                }
                let control = request.control_id.clone();
                match self.start_cooling(crate::cooling_sessions::StartRequest {
                    origin: Some("profile"),
                    ..request.clone()
                }) {
                    Ok(_) => started.push(control),
                    Err(error) => self.cooling_assignments.flag(&control, error),
                }
            }
        }
        let saved: crate::background::BackgroundRequest =
            serde_json::from_value(self.background.view()["saved"].clone()).unwrap_or_default();
        let background_changed =
            serde_json::to_value(&saved).ok() != serde_json::to_value(profile.background()).ok();
        if background_changed {
            self.background.apply(profile.background(), entries)?;
        }
        self.cooling_profiles.mark_active(name)?;
        Ok(json!({
            "profile": name,
            "started": started,
            "restarting": restarting,
            "background_applied": background_changed,
        }))
    }

    /// Starts profile channels once their previous job returned (bounded wait).
    fn start_pending_profile_channels(&mut self) {
        if self.profile_pending.is_empty() {
            return;
        }
        let busy: BTreeSet<_> = self
            .cooling_sessions
            .active()
            .into_iter()
            .filter_map(|j| j.control_id)
            .collect();
        for (mut request, since) in std::mem::take(&mut self.profile_pending) {
            let control = request.control_id.clone();
            if busy.contains(&control) {
                if since.elapsed() < Duration::from_secs(10) {
                    self.profile_pending.push((request, since));
                } else {
                    self.cooling_assignments.flag(
                        &control,
                        "Previous controller did not return in time; activate the profile again"
                            .into(),
                    );
                }
                continue;
            }
            request.origin = Some("profile");
            if let Err(error) = self.start_cooling(request) {
                self.cooling_assignments.flag(&control, error);
            }
        }
    }

    /// After a revocation, re-validate the saved background channels under the
    /// new policy, drop those no longer permitted and hand the result to the
    /// protected service (UAC). Returns whether a re-apply was started.
    pub fn reapply_background(&mut self) -> bool {
        let saved = self.background.view()["saved"].clone();
        let Ok(request) = serde_json::from_value::<crate::background::BackgroundRequest>(saved)
        else {
            return false;
        };
        if request.channels.is_empty() {
            return false;
        }
        let mut kept = crate::background::BackgroundRequest::default();
        let mut entries = Vec::new();
        for channel in request.channels {
            let Ok(policy) = self.cooling_policy(&channel.control_id) else {
                continue;
            };
            let bands = self.plausibility(&channel.control_id);
            if let Ok(entry) = crate::background::protected_entry(&channel, &policy, bands.as_ref())
            {
                entries.push(entry);
                kept.channels.push(channel);
            }
        }
        self.background.apply(kept, entries).is_ok()
    }

    /// Store a finished guided channel test once (bound to its identity).
    fn record_channel_test(&mut self) {
        let status = self.cooling_sessions.status();
        if status.state != "completed"
            || !matches!(status.mode.as_deref(), Some("channel_test" | "calibration"))
            || status.job_id.is_none()
            || status.job_id == self.recorded_test_job
        {
            return;
        }
        self.recorded_test_job = status.job_id;
        let (Some(control_id), Some(result)) = (
            status.control_id.as_deref(),
            status.report.as_ref().and_then(|r| r.calibration.as_ref()),
        ) else {
            return;
        };
        if let Some(identity) = self.channel_identity(control_id) {
            let recorded = if status.mode.as_deref() == Some("calibration") {
                self.fan_support.record_calibration(identity, result)
            } else {
                self.fan_support.record_test(identity, result)
            };
            if let Err(error) = recorded {
                tracing::warn!(%error, "channel test result not saved");
            }
        }
    }

    /// All cached sensor providers, without introducing non-RGB devices into devices.list.
    /// Connects to the protected motherboard service, at the start or as soon as
    /// it has been set up. Opens no hardware itself.
    pub fn enable_mainboard(&mut self, library: std::path::PathBuf) -> Result<(), String> {
        if self.mainboard.started() {
            return Ok(());
        }
        let helper = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("freergb-mainboard.exe");
        self.mainboard
            .start(helper.clone(), library, self.hardware_allowed)?;
        self.background = std::mem::take(&mut self.background).enable(helper.clone());
        self.cooling_sessions = crate::cooling_sessions::CoolingSessions::enable(helper)?;
        Ok(())
    }

    pub fn monitoring_sensors(&self) -> Vec<crate::mainboard::SensorEntry> {
        let mut entries = self.mainboard.sensors();
        entries.extend(self.hwmon.sensors());
        entries.extend(self.storage_temps.sensors());
        entries.extend(self.gpu.temps.sensors());
        entries.extend(self.cooling_plugins.sensors());
        for device in self.devices() {
            for mut sensor in device.sensors {
                if device.status != DeviceStatus::Connected {
                    sensor.value = None;
                }
                entries.push(crate::mainboard::SensorEntry {
                    provider: "device",
                    device_id: device.info.id.0.clone(),
                    device_name: device.info.name.clone(),
                    sensor,
                });
            }
        }
        entries
    }

    pub fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            audio: match (&self.audio, &self.audio_error) {
                (Some(a), _) => Some(format!("capturing: {}", a.device_name())),
                (None, Some(e)) => Some(format!("error: {e}")),
                _ => None,
            },
            screen: match (&self.screen, &self.screen_error) {
                (Some(s), _) => Some(format!("capturing: {}", s.monitor_name())),
                (None, Some(e)) => Some(format!("error: {e}")),
                _ => None,
            },
            conflicts: self.conflicts.clone(),
            background_software: self.background_software.clone(),
            hardware_held: self.startup.held(),
            uptime_s: self.started.elapsed().as_secs_f64(),
            ticks: self.ticks,
            target_fps: self.target_fps,
            measured_fps: self.fps_window.2,
            effect: self.spec.clone(),
            brightness: self.brightness,
            devices: self.workers.len(),
            cooling_support: self
                .mainboard
                .channels()
                .into_iter()
                .filter(|c| c.kind == "control" && c.control_available)
                .map(|c| {
                    let support = c.support.clone();
                    CoolingSupportEntry {
                        name: c.name,
                        tier: support
                            .as_ref()
                            .map_or("unknown".into(), |s| s.tier.clone()),
                        register_readback: support.as_ref().is_some_and(|s| s.register_readback),
                        software_mode: support.as_ref().is_some_and(|s| s.software_mode),
                        held_full: support.as_ref().is_some_and(|s| s.held_full),
                    }
                })
                .collect(),
        }
    }

    /// Stops every worker; each releases its device back to hardware mode.
    /// Waits until all workers have finished.
    pub fn shutdown(&mut self) {
        self.openrgb_server.stop();
        let _ = self
            .controls
            .call("macros.cancel", &serde_json::Value::Null);
        self.device_macros.disable();
        self.keyboard.stop();
        self.hwmon.shutdown();
        if let Err(error) = self.gpu.release(None) {
            tracing::warn!(%error, "GPU fans not released on shutdown");
        }
        // Not left to `Drop`: other threads still hold the engine when the
        // process ends.
        self.cooling_plugins.shutdown();
        self.cooling_sessions.shutdown(SESSION_RETURN);
        for w in &self.workers {
            w.stop.store(true, Ordering::SeqCst);
            w.slot.1.notify_one();
        }
        for w in &mut self.workers {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
        // Last: the workers above still restore modes over this connection.
        self.openrgb.shutdown();
    }
}

/// How long shutdown waits for the live sessions to return their channels.
/// Later the worker's own lease does it.
const SESSION_RETURN: Duration = Duration::from_secs(5);

/// Notices live sessions that a suspend of the computer ended: their leases
/// expire, and the protected worker returns the channels to firmware.
#[derive(Default)]
struct LiveCooling {
    running: BTreeSet<String>,
    seen: Option<Instant>,
    restart_at: Option<Instant>,
}

impl LiveCooling {
    /// Longer than any session lease; the caller steps every second.
    const GAP: Duration = Duration::from_secs(5);
    /// Sensors and drivers need a moment after waking up.
    const SETTLE: Duration = Duration::from_secs(10);
    const PATIENCE: Duration = Duration::from_secs(30);

    fn restart(&mut self, at: Instant) {
        self.restart_at = Some(at);
        self.seen = None;
    }

    /// Returns the channels to start again.
    fn step(&mut self, active: BTreeSet<String>, now: Instant) -> BTreeSet<String> {
        let gap = self
            .seen
            .replace(now)
            .is_some_and(|at| now.saturating_duration_since(at) >= Self::GAP);
        if gap {
            self.restart_at = Some(now + Self::SETTLE);
        }
        let Some(at) = self.restart_at else {
            self.running = active;
            return BTreeSet::new();
        };
        // A session that still returns its channel would refuse the new one.
        if now < at || (!self.running.is_disjoint(&active) && now < at + Self::PATIENCE) {
            return BTreeSet::new();
        }
        self.restart_at = None;
        let ended = &self.running - &active;
        self.running = active;
        ended
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freergb_core::Rgb;
    use freergb_device_api::{DeviceError, VirtualDevice};

    /// Polls `cond` for up to two seconds.
    fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn matching_shows_one_colour_and_saves_nothing() {
        let mut e = Engine::new(EffectSpec::default_for("solid").unwrap(), 30);
        let devices = ["a", "b"].map(|n| VirtualDevice::new(n, LedLayout::strip(1)));
        let logs = devices.each_ref().map(VirtualDevice::frame_log);
        for device in devices {
            e.add_device(Box::new(device));
        }
        let shown = |e: &mut Engine| {
            for _ in 0..100 {
                e.tick(Instant::now());
                std::thread::sleep(Duration::from_millis(5));
            }
            logs.each_ref().map(|l| l.last().unwrap().colors()[0])
        };
        let less_red = Balance {
            red: 50.0,
            ..Balance::default()
        };
        let view = |id: &str| MatchView {
            target: MatchTarget::Device(id.into()),
            balance: less_red,
            color: freergb_core::Rgb::new(200, 100, 200),
            others: 0.5,
        };
        assert!(e.match_colors(Some(view("virtual:c"))).is_err());
        e.set_device_brightness("virtual:a", 0.1);
        e.match_colors(Some(view("virtual:b"))).unwrap();
        let [a, b] = shown(&mut e);
        assert_eq!(a, freergb_core::Rgb::new(100, 50, 100));
        assert_eq!(b, freergb_core::Rgb::new(100, 100, 200));
        assert!(e.current_state().device_balance.is_empty());

        // The depth of a device counts, because it does so afterwards as well.
        e.set_device_gamma("virtual:b", 2.0);
        e.set_device_gamma("virtual:a", 2.0);
        e.match_colors(Some(view("virtual:b"))).unwrap();
        let [a, b] = shown(&mut e);
        assert_eq!(b, freergb_core::Rgb::new(79, 39, 157));
        assert!(a.b.abs_diff(78) <= 1 && a.g.abs_diff(19) <= 1, "{a:?}");
        e.set_device_gamma("virtual:a", 1.0);
        e.set_device_gamma("virtual:b", 1.0);

        // It ends by itself when the app goes away.
        e.matching.as_mut().unwrap().1 = Instant::now() - MATCH_TIME;
        e.set_device_brightness("virtual:a", 1.0);
        let [a, b] = shown(&mut e);
        assert!(e.matching.is_none());
        assert_eq!(a, b);

        assert!(e.set_device_balance("virtual:b", less_red));
        assert!(!e.set_device_balance("virtual:c", less_red));
        let [a, b] = shown(&mut e);
        assert_eq!(b, less_red.apply(a));
        assert!(e.set_device_balance("virtual:b", Balance::default()));
        assert!(e.current_state().device_balance.is_empty());
    }

    #[test]
    fn colours_are_unchanged_until_the_user_sets_a_depth() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        assert_eq!(e.gamma_of("hid:0b05:19af:x"), 1.0);
        e.device_gamma.insert("hid:0b05:19af:x".into(), 1.4);
        assert_eq!(e.gamma_of("hid:0b05:19af:x"), 1.4);
    }

    #[test]
    fn driver_gpu_temperatures_are_curve_sources() {
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        let now = Instant::now();
        engine.gpu.temps.set_for_test("nvml:GPU-1", now, Some(57.0));
        engine.tick(now);
        let catalog = engine
            .controls
            .call("cooling.sensors.catalog", &serde_json::Value::Null)
            .unwrap();
        assert_eq!(catalog[0]["id"], r#"["nvml:GPU-1","temperature/core"]"#);
        assert_eq!(catalog[0]["category"], "gpu");
        assert_eq!(catalog[0]["value"], 57.0);
        assert_eq!(engine.monitoring_sensors()[0].provider, "gpu.driver");
    }

    #[test]
    fn renders_to_virtual_device_with_brightness() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::WHITE }, 30);
        let dev = VirtualDevice::new("v", LedLayout::strip(4));
        let log = dev.frame_log();
        e.add_device(Box::new(dev));
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));

        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 1));
        assert_eq!(log.last().unwrap().colors(), &[Rgb::WHITE; 4]);

        e.set_brightness(0.5);
        e.set_effect(EffectSpec::Solid { color: Rgb::RED });
        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 2));
        assert_eq!(log.last().unwrap().colors(), &[Rgb::new(128, 0, 0); 4]);
        assert_eq!(e.devices()[0].frames, 2);
        e.shutdown();
        assert_eq!(e.devices()[0].status, DeviceStatus::Disconnected);
    }

    #[test]
    fn keyboard_overlay_targets_keys_respects_brightness_and_returns_to_base() {
        struct Keyboard {
            inner: VirtualDevice,
            info: DeviceInfo,
        }
        impl RgbDevice for Keyboard {
            fn info(&self) -> &DeviceInfo {
                &self.info
            }
            fn key_map(&self) -> std::collections::BTreeMap<u16, usize> {
                [(4, 0), (5, 1)].into()
            }
            fn layout(&self) -> &LedLayout {
                self.inner.layout()
            }
            fn connect(&mut self) -> Result<(), DeviceError> {
                self.inner.connect()
            }
            fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
                self.inner.push_frame(frame)
            }
            fn status(&self) -> DeviceStatus {
                self.inner.status()
            }
            fn disconnect(&mut self, color: Option<Rgb>) -> Result<(), DeviceError> {
                self.inner.disconnect(color)
            }
        }
        let inner = VirtualDevice::new("keyboard", LedLayout::strip(2));
        let log = inner.frame_log();
        let mut info = inner.info().clone();
        info.kind = freergb_device_api::DeviceKind::Keyboard;
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.keyboard
            .configure(freergb_effects::keyboard::ReactiveConfig {
                fade_ms: 50,
                color: Rgb::RED,
                devices: [info.id.0.clone()].into(),
                ..Default::default()
            })
            .unwrap();
        e.add_device(Box::new(Keyboard { inner, info }));
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));
        e.keyboard.preview(4).unwrap();
        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 1));
        let frame = log.last().unwrap();
        assert!(frame.colors()[0].r > 0);
        assert_eq!(frame.colors()[1], Rgb::BLUE);
        assert_eq!(e.keyboard.status()["state"], "disabled"); // Preview installs no input hook.
        e.set_brightness(0.0);
        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 2));
        assert_eq!(log.last().unwrap(), Frame::solid(2, Rgb::BLACK));
        std::thread::sleep(Duration::from_millis(60));
        e.set_brightness(1.0);
        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 3));
        assert_eq!(log.last().unwrap(), Frame::solid(2, Rgb::BLUE));
    }

    #[test]
    fn changed_settings_of_a_package_do_not_restart_its_movement() {
        use freergb_effect_host::marketplace::Manager;
        let root = std::env::temp_dir().join(format!("freergb-carried-{}", std::process::id()));
        let manager = Manager::new(root.clone()).unwrap();
        manager.install("poison").unwrap();
        assert!(wait_until(|| !manager.busy()));
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.marketplace = Some(manager);
        let poison = |parameters: &[(&str, f64)]| EffectSpec::Marketplace {
            id: "poison".into(),
            version: "1.5.1".into(),
            parameters: parameters
                .iter()
                .map(|(k, v)| ((*k).to_owned(), *v))
                .collect(),
        };
        let spec = poison(&[("speed", 1.0)]);
        assert_eq!(e.needs_of(&spec).ripple, Some(Rgb::new(0xf0, 0xeb, 0xff)));
        let quiet = poison(&[("key_ripple", 0.0)]);
        assert_eq!(e.needs_of(&quiet).ripple, None);
        let start = Instant::now().checked_sub(Duration::from_secs(8)).unwrap();
        let elapsed = |next: &EffectSpec| {
            let start = e.carried_start((&spec, start), next)?;
            Some(start.elapsed().as_secs_f64().round())
        };
        assert_eq!(elapsed(&poison(&[("deep", 255.0)])), Some(8.0));
        assert_eq!(elapsed(&poison(&[("speed", 2.0)])), Some(4.0));
        assert_eq!(elapsed(&poison(&[("speed", 0.5)])), Some(16.0));
        assert_eq!(elapsed(&EffectSpec::Solid { color: Rgb::RED }), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn calm_parts_leave_the_keyboard_lively() {
        use freergb_effect_host::marketplace::Manager;
        let root = std::env::temp_dir().join(format!("freergb-calm-{}", std::process::id()));
        let manager = Manager::new(root.clone()).unwrap();
        manager.install("poison").unwrap();
        assert!(wait_until(|| !manager.busy()));
        let poison = |calm: Option<f64>, deep: f64| EffectSpec::Marketplace {
            id: "poison".into(),
            version: "1.5.1".into(),
            parameters: calm
                .map(|v| (CALM_PARTS.to_owned(), v))
                .into_iter()
                .chain([("deep".to_owned(), deep)])
                .collect(),
        };
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.marketplace = Some(manager);
        for id in ["keyboard", "fan"] {
            e.add_device(Box::new(VirtualDevice::new(id, LedLayout::strip(2))));
        }
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));
        guard(&e.workers[0].view).info.kind = freergb_device_api::DeviceKind::Keyboard;

        // The setting is on unless it is switched off.
        e.try_set_effect(poison(None, 1.0)).unwrap();
        e.tick(Instant::now());
        assert_eq!(e.running.len(), 1);
        assert_eq!(e.running[0].spec, poison(Some(0.0), 1.0));
        assert!(e.running[0].error().is_none());
        assert_eq!(e.running[0].start(), Some(e.effect_start));
        let keyboard = e.workers[0].id.0.clone();
        assert_eq!(e.shown.effects.keys().collect::<Vec<_>>(), [&keyboard]);
        assert!(e.device_effects().is_empty(), "nothing the user chose");
        assert!(e.devices().iter().all(|d| d.effects.is_none()));

        // Who looks at the canvas sees both, also where no keyboard is.
        e.canvas_watchers.fetch_add(1, Ordering::SeqCst);
        e.tick(Instant::now());
        let (main, lively) = e.shown_canvas();
        let lively = lively.unwrap();
        assert_eq!((main.len(), lively.len()), (96 * 60, 96 * 60));
        let lit = |picture: &[Rgb]| picture.iter().filter(|c| **c != Rgb::BLACK).count();
        assert!(lit(&main) > 3000 && lit(&lively) > 3000);
        assert_ne!(main, lively);

        // An effect of its own follows the same rule.
        e.set_device_effect(change("keyboard", None, Some(poison(Some(0.7), 2.0))))
            .unwrap();
        e.tick(Instant::now());
        assert_eq!(e.running.len(), 1);
        assert_eq!(e.running[0].spec, poison(Some(0.0), 2.0));
        assert_eq!(e.ripple_on(&keyboard), Some(Rgb::new(0xf0, 0xeb, 0xff)));
        e.clear_device_effects(None).unwrap();

        // As lively everywhere: one picture is enough.
        e.try_set_effect(poison(Some(0.0), 1.0)).unwrap();
        e.tick(Instant::now());
        assert!(e.running.is_empty());
        assert!(e.shown_canvas().1.is_none());
        drop(e);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_build_with_a_newer_package_keeps_the_saved_settings() {
        use freergb_effect_host::marketplace::Manager;
        let root = std::env::temp_dir().join(format!("freergb-moved-{}", std::process::id()));
        let store = root.join("effects-store");
        let manager = Manager::new(store.clone()).unwrap();
        manager.install("poison").unwrap();
        assert!(wait_until(|| !manager.busy()));
        drop(manager);
        // What an earlier build left behind: its own version, vouched for by nobody.
        let packages = store.join("packages/poison");
        for file in [
            packages.join("1.5.1.json"),
            packages.join("1.5.1.wasm"),
            store.join("installed.json"),
        ] {
            let mut bytes = std::fs::read(&file).unwrap();
            if file.extension().is_some_and(|e| e == "json") {
                let text = String::from_utf8(bytes).unwrap();
                bytes = text.replace("1.5.1", "1.1.0").into_bytes();
            }
            std::fs::remove_file(&file).unwrap();
            let name = file.file_name().unwrap().to_str().unwrap();
            std::fs::write(file.with_file_name(name.replace("1.5.1", "1.1.0")), bytes).unwrap();
        }
        let poison = |version: &str| EffectSpec::Marketplace {
            id: "poison".into(),
            version: version.into(),
            parameters: [("deep".to_owned(), 255.0), ("speed".to_owned(), 2.0)].into(),
        };
        let mut state = state::State {
            effect: poison("1.1.0"),
            ..state::State::default()
        };
        let own = device_effects::DeviceEffects {
            effect: Some(poison("1.1.0")),
            ..Default::default()
        };
        state.device_effects.insert("board".into(), own);
        let path = root.join("state.json");
        state::save(&path, &state).unwrap();

        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.marketplace = Some(Manager::new(store).unwrap());
        let e = e.with_state_file(path);
        assert_eq!(e.effect(), &poison("1.5.1"));
        assert_eq!(e.device_effects["board"].effect, Some(poison("1.5.1")));
        // A version nobody has, with settings the installed one does not know.
        let mut unknown = poison("0.1.0");
        if let EffectSpec::Marketplace { parameters, .. } = &mut unknown {
            parameters.insert("other".into(), 1.0);
        }
        assert_eq!(e.moved(unknown.clone()), unknown);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn effect_ripples_stay_on_the_keyboard_and_follow_the_switch() {
        struct Named(VirtualDevice, DeviceInfo);
        impl RgbDevice for Named {
            fn info(&self) -> &DeviceInfo {
                &self.1
            }
            fn layout(&self) -> &LedLayout {
                self.0.layout()
            }
            fn connect(&mut self) -> Result<(), DeviceError> {
                self.0.connect()
            }
            fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
                self.0.push_frame(frame)
            }
            fn status(&self) -> DeviceStatus {
                self.0.status()
            }
            fn disconnect(&mut self, color: Option<Rgb>) -> Result<(), DeviceError> {
                self.0.disconnect(color)
            }
        }
        let on = |v: f64| [("key_ripple".to_owned(), v)].into();
        assert_eq!(key_ripple(&on(0.0)), None);
        assert_eq!(key_ripple(&Default::default()), None);
        assert_eq!(key_ripple(&on(1.0)), Some(Rgb::WHITE));

        let mut layout = LedLayout::strip(2);
        layout.leds[0].name = "Key: A".into();
        let inner = VirtualDevice::new("keyboard", layout);
        let fan = VirtualDevice::new("fan", LedLayout::strip(2));
        let (keys, blades) = (inner.frame_log(), fan.frame_log());
        let mut info = inner.info().clone();
        info.kind = freergb_device_api::DeviceKind::Keyboard;
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.add_device(Box::new(Named(inner, info)));
        e.add_device(Box::new(fan));
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));
        e.effect_needs.ripple = Some(Rgb::RED);
        e.tick(Instant::now());
        e.keyboard.preview(4).unwrap();
        e.tick(Instant::now());
        assert!(wait_until(|| keys
            .last()
            .is_some_and(|f| f.colors()[0].r > 100)));
        // Each device has its own thread, which may still be at its first frame.
        assert!(wait_until(
            || blades.last() == Some(Frame::solid(2, Rgb::BLUE))
        ));
        e.effect_needs.ripple = None;
        e.tick(Instant::now());
        assert!(wait_until(
            || keys.last().unwrap() == Frame::solid(2, Rgb::BLUE)
        ));
    }

    #[test]
    fn worker_polls_maintenance_while_no_frames_arrive() {
        struct Maintenance(VirtualDevice, Arc<std::sync::atomic::AtomicUsize>);
        impl RgbDevice for Maintenance {
            fn info(&self) -> &DeviceInfo {
                self.0.info()
            }
            fn layout(&self) -> &LedLayout {
                self.0.layout()
            }
            fn status(&self) -> DeviceStatus {
                self.0.status()
            }
            fn connect(&mut self) -> Result<(), DeviceError> {
                self.0.connect()
            }
            fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
                self.0.push_frame(frame)
            }
            fn disconnect(&mut self, color: Option<Rgb>) -> Result<(), DeviceError> {
                self.0.disconnect(color)
            }
            fn poll(&mut self) -> Result<(), DeviceError> {
                self.1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let inner = VirtualDevice::new("maintenance", LedLayout::strip(1));
        let log = inner.frame_log();
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30);
        e.add_device(Box::new(Maintenance(inner, polls.clone())));
        assert!(wait_until(|| polls.load(Ordering::SeqCst) >= 2));
        assert_eq!(log.total(), 0);
        e.shutdown();
        let stopped = polls.load(Ordering::SeqCst);
        std::thread::sleep(WORKER_POLL * 2);
        assert_eq!(polls.load(Ordering::SeqCst), stopped);
    }

    /// Fails the first `fail_connects` connects; optionally sleeps per frame.
    struct Flaky {
        inner: VirtualDevice,
        fail_connects: u32,
        frame_delay: Duration,
    }

    impl RgbDevice for Flaky {
        fn info(&self) -> &DeviceInfo {
            self.inner.info()
        }
        fn connect(&mut self) -> Result<(), DeviceError> {
            if self.fail_connects > 0 {
                self.fail_connects -= 1;
                return Err(DeviceError::Protocol("simulated".into()));
            }
            self.inner.connect()
        }
        fn layout(&self) -> &LedLayout {
            self.inner.layout()
        }
        fn push_frame(&mut self, f: &Frame) -> Result<(), DeviceError> {
            std::thread::sleep(self.frame_delay);
            self.inner.push_frame(f)
        }
        fn status(&self) -> DeviceStatus {
            self.inner.status()
        }
        fn disconnect(&mut self, c: Option<Rgb>) -> Result<(), DeviceError> {
            self.inner.disconnect(c)
        }
    }

    #[test]
    fn retries_failed_connect_after_backoff() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::BLUE }, 30)
            .with_retry_interval(Duration::from_millis(50));
        let inner = VirtualDevice::new("flaky", LedLayout::strip(2));
        let log = inner.frame_log();
        e.add_device(Box::new(Flaky {
            inner,
            fail_connects: 1,
            frame_delay: Duration::ZERO,
        }));
        assert!(wait_until(|| e.devices()[0].last_error.is_some()));
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));
        assert_eq!(e.devices()[0].last_error, None);
        e.tick(Instant::now());
        assert!(wait_until(|| log.total() == 1));
    }

    /// Connects, then reports "unplugged" on the first frame.
    struct Unplugged(VirtualDevice);

    impl RgbDevice for Unplugged {
        fn info(&self) -> &DeviceInfo {
            self.0.info()
        }
        fn connect(&mut self) -> Result<(), DeviceError> {
            self.0.connect()
        }
        fn layout(&self) -> &LedLayout {
            self.0.layout()
        }
        fn push_frame(&mut self, _f: &Frame) -> Result<(), DeviceError> {
            Err(DeviceError::Transport(
                freergb_device_api::TransportError::Disconnected,
            ))
        }
        fn status(&self) -> DeviceStatus {
            self.0.status()
        }
        fn disconnect(&mut self, c: Option<Rgb>) -> Result<(), DeviceError> {
            self.0.disconnect(c)
        }
    }

    #[test]
    fn unplugged_device_is_pruned_and_can_be_re_added() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        e.add_device(Box::new(Unplugged(VirtualDevice::new(
            "plug",
            LedLayout::strip(1),
        ))));
        let id = e.devices()[0].info.id.clone();
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));
        e.tick(Instant::now());
        assert!(
            wait_until(|| e.prune_finished() == 1),
            "worker should end after unplug"
        );
        assert!(!e.has_device(&id));
        e.add_device(Box::new(VirtualDevice::new("plug", LedLayout::strip(1))));
        assert!(e.has_device(&id));
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));
    }

    #[test]
    fn a_device_opened_while_lighting_is_paused_is_not_added() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        let device = || Box::new(VirtualDevice::new("late", LedLayout::strip(1)));
        e.set_lighting_paused(true);
        assert!(!e.add_scanned(device()));
        assert!(e.devices().is_empty());
        e.set_lighting_paused(false);
        assert!(e.add_scanned(device()));
        assert_eq!(e.devices().len(), 1);
    }

    #[test]
    fn release_hardware_keeps_virtual_devices() {
        struct Hw(VirtualDevice, DeviceInfo);
        impl RgbDevice for Hw {
            fn info(&self) -> &DeviceInfo {
                &self.1
            }
            fn connect(&mut self) -> Result<(), DeviceError> {
                self.0.connect()
            }
            fn layout(&self) -> &LedLayout {
                self.0.layout()
            }
            fn push_frame(&mut self, f: &Frame) -> Result<(), DeviceError> {
                self.0.push_frame(f)
            }
            fn status(&self) -> DeviceStatus {
                self.0.status()
            }
            fn disconnect(&mut self, c: Option<Rgb>) -> Result<(), DeviceError> {
                self.0.disconnect(c)
            }
        }
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        let inner = VirtualDevice::new("kb", LedLayout::strip(1));
        let mut info = inner.info().clone();
        info.id = DeviceId("hid:1b1c:1bfd:test".into());
        e.add_device(Box::new(Hw(inner, info)));
        e.add_device(Box::new(VirtualDevice::new("virt", LedLayout::strip(1))));
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));
        assert_eq!(e.release_hardware(), 1);
        assert_eq!(e.devices().len(), 1);
        assert_eq!(e.devices()[0].info.id.0, "virtual:virt");
    }

    #[test]
    fn temperatures_take_the_hottest_fresh_reading_per_kind() {
        let sensor = |name: &str, value: f64, age_ms: u64| json!({"id":name,"name":name,"unit":"°C","value":value,"age_ms":age_ms});
        let device = |id: &str, sensors: Vec<Value>| json!({"status":"Connected","provider":"x","info":{"id":id,"name":id},"sensors":sensors});
        let mut gone = device("nvme-1", vec![sensor("Composite", 70.0, 0)]);
        gone["status"] = json!("Disconnected");
        let all = temperatures(&json!([
            device(
                "mainboard.lhm:/amdcpu/0",
                vec![
                    sensor("Tctl", 61.0, 0),
                    sensor("CCD1", 58.0, 0),
                    sensor("CPU Core Distance to TjMax", 99.0, 0),
                    sensor("CCD2", 95.0, 60_000),
                ],
            ),
            device("hwmon:amdgpu-0", vec![sensor("edge", 48.5, 0)]),
            device("hub", vec![sensor("Liquid temperature", 33.0, 0)]),
            device("hwmon:nct6798", vec![sensor("SYSTIN", 120.0, 0)]),
            gone,
        ]));
        assert_eq!(
            all,
            freergb_core::Temperatures {
                cpu: Some(61.0),
                gpu: Some(48.5),
                liquid: Some(33.0),
                storage: None,
            }
        );
    }

    #[test]
    fn failed_effect_selection_preserves_current_effect() {
        let spec = EffectSpec::Solid { color: Rgb::RED };
        let mut engine = Engine::new(spec.clone(), 30);
        assert!(engine
            .try_set_effect(EffectSpec::Marketplace {
                id: "missing".into(),
                version: "1.0.0".into(),
                parameters: Default::default()
            })
            .is_err());
        assert_eq!(engine.effect(), &spec);
    }

    #[test]
    fn runtime_fault_restores_previous_effect_and_exposes_error() {
        let spec = EffectSpec::Solid { color: Rgb::RED };
        let mut engine = Engine::new(spec.clone(), 30);
        engine.effect_fallback = Some(PreviousEffect {
            effect: spec.build(),
            spec: spec.clone(),
            start: Instant::now(),
            fault: freergb_effect_host::runtime::WasmEffect::fault(),
        });
        engine.spec = EffectSpec::Marketplace {
            id: "fixture".into(),
            version: "1.0.0".into(),
            parameters: Default::default(),
        };
        *engine.effect_fault.lock().unwrap() = Some("synthetic child crash".into());
        engine.tick(Instant::now());
        assert_eq!(engine.effect(), &spec);
        assert_eq!(engine.canvas.get(0, 0), Some(Rgb::RED));
        assert_eq!(engine.runtime_error_code(), Some("FX_RUNTIME_FAULT"));
        assert_eq!(
            engine.runtime_error().as_deref(),
            Some("synthetic child crash")
        );
        engine
            .try_set_effect(EffectSpec::Solid { color: Rgb::BLUE })
            .unwrap();
        assert!(engine.runtime_error().is_none());
    }

    #[test]
    fn unavailable_previous_package_falls_back_to_black_in_the_same_frame() {
        let spec = EffectSpec::Marketplace {
            id: "fixture".into(),
            version: "1.0.0".into(),
            parameters: Default::default(),
        };
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        let previous_fault = freergb_effect_host::runtime::WasmEffect::fault();
        *previous_fault.lock().unwrap() = Some("previous package removed".into());
        engine.effect_fallback = Some(PreviousEffect {
            effect: EffectSpec::Solid { color: Rgb::BLUE }.build(),
            spec: spec.clone(),
            start: Instant::now(),
            fault: previous_fault,
        });
        engine.spec = spec;
        *engine.effect_fault.lock().unwrap() = Some("current child crashed".into());
        engine.tick(Instant::now());
        assert_eq!(engine.effect(), &EffectSpec::Solid { color: Rgb::BLACK });
        assert_eq!(engine.canvas.get(0, 0), Some(Rgb::BLACK));
        assert_eq!(engine.runtime_error_code(), Some("FX_RUNTIME_FAULT"));
    }

    fn change(id: &str, zone: Option<&str>, effect: Option<EffectSpec>) -> device_effects::Change {
        device_effects::Change {
            id: format!("virtual:{id}"),
            zone: zone.map(str::to_owned),
            leds: None,
            effect,
            span: Default::default(),
        }
    }

    /// Ticks once and returns the frame that reached the device.
    fn next_frame(
        e: &mut Engine,
        log: &freergb_device_api::virtual_device::FrameLog,
        now: Instant,
    ) -> Vec<Rgb> {
        let before = log.total();
        e.tick(now);
        assert!(wait_until(|| log.total() > before));
        log.last().unwrap().colors().to_vec()
    }

    #[test]
    fn devices_and_zones_run_different_effects_at_the_same_time() {
        let solid = |color| EffectSpec::Solid { color };
        let mut e = Engine::new(solid(Rgb::WHITE), 30);
        let mut fans = LedLayout::strip(4);
        for (led, name) in
            fans.leds
                .iter_mut()
                .zip(["Fan 1 LED 1", "Fan 1 LED 2", "Fan 2 LED 1", "Fan 2 LED 2"])
        {
            led.name = name.into();
        }
        let hub = VirtualDevice::new("hub", fans);
        let mouse = VirtualDevice::new("mouse", LedLayout::strip(2));
        let (hub_log, mouse_log) = (hub.frame_log(), mouse.frame_log());
        e.add_device(Box::new(hub));
        e.add_device(Box::new(mouse));
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));
        let now = Instant::now();
        assert_eq!(next_frame(&mut e, &hub_log, now), [Rgb::WHITE; 4]);
        assert!(e.running.is_empty(), "nothing extra without assignments");

        e.set_device_effect(change("hub", None, Some(solid(Rgb::BLUE))))
            .unwrap();
        e.set_device_effect(change("hub", Some("Fan 2"), Some(solid(Rgb::RED))))
            .unwrap();
        assert_eq!(
            next_frame(&mut e, &hub_log, now),
            [Rgb::BLUE, Rgb::BLUE, Rgb::RED, Rgb::RED]
        );
        assert!(wait_until(|| mouse_log.total() == 2));
        assert_eq!(mouse_log.last().unwrap().colors(), &[Rgb::WHITE; 2]);

        // The main effect only reaches what has none of its own.
        e.set_effect(solid(Rgb::GREEN));
        assert_eq!(next_frame(&mut e, &mouse_log, now), [Rgb::GREEN; 2]);
        e.set_device_effect(change("hub", None, None)).unwrap();
        assert_eq!(
            next_frame(&mut e, &hub_log, now),
            [Rgb::GREEN, Rgb::GREEN, Rgb::RED, Rgb::RED]
        );
        assert_eq!(e.clear_device_effects(None).unwrap(), 1);
        assert_eq!(next_frame(&mut e, &hub_log, now), [Rgb::GREEN; 4]);
        assert!(e.running.is_empty());
    }

    #[test]
    fn equal_effects_share_an_instance_and_span_decides_the_placement() {
        let gradient = EffectSpec::Gradient {
            from: Rgb::BLACK,
            to: Rgb::WHITE,
            angle_deg: 0.0,
        };
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        let a = VirtualDevice::new("a", LedLayout::strip(2));
        let b = VirtualDevice::new("b", LedLayout::strip(2));
        let (a_log, b_log) = (a.frame_log(), b.frame_log());
        e.add_device(Box::new(a));
        e.add_device(Box::new(b));
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));
        let left = Region {
            w: 0.1,
            ..Region::FULL
        };
        for id in ["virtual:a", "virtual:b"] {
            e.set_device_region(id, left);
        }
        e.set_device_effect(change("a", None, Some(gradient.clone())))
            .unwrap();
        e.set_device_effect(device_effects::Change {
            span: device_effects::Span::Canvas,
            ..change("b", None, Some(gradient))
        })
        .unwrap();
        let whole = next_frame(&mut e, &a_log, Instant::now());
        assert!(wait_until(|| b_log.total() == 1));
        let part = b_log.last().unwrap().colors().to_vec();
        assert_eq!(e.running.len(), 1);
        assert!(whole[1].r > 150, "whole gradient: {whole:?}");
        assert!(part[1].r < 50, "left tenth only: {part:?}");
        // Unplugged devices keep their assignment but cost nothing.
        e.remove_devices(|_| true);
        e.tick(Instant::now());
        assert!(e.running.is_empty());
        assert_eq!(e.device_effects().len(), 2);
    }

    #[test]
    fn new_screen_settings_restart_the_screen_effects_of_devices() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        e.add_device(Box::new(VirtualDevice::new("v", LedLayout::strip(2))));
        let ambience = EffectSpec::ScreenAmbience { saturation: 1.0 };
        e.running.push(Running::new(
            ambience.clone(),
            ambience.build(),
            e.needs_of(&ambience),
            freergb_effect_host::runtime::WasmEffect::fault(),
            Canvas::new(1, 1),
        ));
        let settings = freergb_screen::CaptureSettings {
            fps: e.screen_settings().fps - 1,
            ..e.screen_settings().clone()
        };
        e.set_screen_settings(settings).unwrap();
        assert!(e.running[0].connected(), "handed the new capture");
        assert!(e.screen.is_some() || e.screen_error.is_some(), "restarted");
    }

    #[test]
    fn failed_device_effect_shows_the_main_effect_and_can_be_retried() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::GREEN }, 30);
        let dev = VirtualDevice::new("v", LedLayout::strip(2));
        let log = dev.frame_log();
        e.add_device(Box::new(dev));
        assert!(wait_until(
            || e.devices()[0].status == DeviceStatus::Connected
        ));
        let missing = EffectSpec::Marketplace {
            id: "missing".into(),
            version: "1.0.0".into(),
            parameters: Default::default(),
        };
        // Selecting it is refused; a profile that contains it still loads.
        assert!(e
            .set_device_effect(change("v", None, Some(missing.clone())))
            .is_err());
        assert!(e.device_effects().is_empty());
        let mut saved = e.current_state();
        saved.device_effects.insert(
            "virtual:v".into(),
            device_effects::DeviceEffects {
                effect: Some(missing),
                ..Default::default()
            },
        );
        e.apply_state(saved);
        assert_eq!(next_frame(&mut e, &log, Instant::now()), [Rgb::GREEN; 2]);
        assert!(e.devices()[0].effect_error.is_some());
        e.set_device_effect(change(
            "v",
            None,
            Some(EffectSpec::Solid { color: Rgb::RED }),
        ))
        .unwrap();
        assert_eq!(next_frame(&mut e, &log, Instant::now()), [Rgb::RED; 2]);
        assert!(e.devices()[0].effect_error.is_none());
    }

    #[test]
    fn lighting_pause_acts_like_a_conflict_and_resumes() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        e.add_device(Box::new(VirtualDevice::new("virt", LedLayout::strip(1))));
        assert_eq!(e.set_lighting_paused(true), 0, "virtual devices stay");
        assert!(e.lighting_paused());
        assert_eq!(e.conflicts(), [PAUSED_BY_USER]);
        e.set_lighting_paused(true);
        assert_eq!(e.conflicts().len(), 1, "no duplicate pause entry");
        e.set_lighting_paused(false);
        assert!(!e.lighting_paused() && e.conflicts().is_empty());
    }

    #[test]
    fn slow_device_does_not_slow_down_fast_device() {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::GREEN }, 60);
        let fast = VirtualDevice::new("fast", LedLayout::strip(2));
        let fast_log = fast.frame_log();
        let slow_inner = VirtualDevice::new("slow", LedLayout::strip(2));
        let slow_log = slow_inner.frame_log();
        e.add_device(Box::new(fast));
        e.add_device(Box::new(Flaky {
            inner: slow_inner,
            fail_connects: 0,
            frame_delay: Duration::from_millis(100),
        }));
        assert!(wait_until(|| e
            .devices()
            .iter()
            .all(|d| d.status == DeviceStatus::Connected)));

        let start = Instant::now();
        for _ in 0..20 {
            e.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        let tick_time = start.elapsed();
        assert!(
            wait_until(|| fast_log.total() >= 15),
            "fast got {}",
            fast_log.total()
        );
        // 20 ticks in ~200 ms: the 100 ms device can take only a few and
        // drops the rest, without stalling the ticks.
        assert!(
            tick_time < Duration::from_millis(600),
            "ticks blocked: {tick_time:?}"
        );
        assert!(slow_log.total() <= 5, "slow got {}", slow_log.total());
        assert!(e.devices()[1].dropped > 0);
        e.shutdown();
    }

    #[test]
    fn a_suspend_restarts_the_channels_that_ran_before_it() {
        let set = |ids: &[&str]| {
            ids.iter()
                .map(|id| (*id).to_owned())
                .collect::<BTreeSet<_>>()
        };
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut live = LiveCooling::default();
        assert!(live.step(set(&["a", "b"]), at(0)).is_empty());
        assert!(live.step(set(&["a"]), at(1)).is_empty(), "b was stopped");
        // An hour asleep; a survives a moment, then its lease has expired.
        assert!(live.step(set(&["a"]), at(3600)).is_empty());
        for s in 3601..3610 {
            assert!(live.step(set(&[]), at(s)).is_empty());
        }
        assert_eq!(live.step(set(&[]), at(3610)), set(&["a"]));
        assert!(live.step(set(&["a"]), at(3611)).is_empty());
        // Nothing to do if every session survived.
        assert!(live.step(set(&["a"]), at(3700)).is_empty());
        for s in 3701..3760 {
            assert!(live.step(set(&["a"]), at(s)).is_empty());
        }
    }
}
#[test]
fn plugin_allowlist_is_atomic_and_no_hardware_is_enforced() {
    let mut engine = Engine::new(
        EffectSpec::Solid {
            color: freergb_core::Rgb::BLACK,
        },
        30,
    );
    let manifest = Manifest {
        api_version: 1,
        id: "blocked".into(),
        name: "Blocked hardware".into(),
        executable: std::env::current_exe().unwrap(),
        args: vec![],
        access: Access::Hardware,
        layout: LedLayout::strip(1),
        timeout_ms: 100,
    };
    assert!(engine
        .configure_plugins(vec![manifest.clone(), manifest.clone()], false)
        .is_err());
    assert!(engine.plugins().is_empty());
    engine.configure_plugins(vec![manifest], false).unwrap();
    assert!(!engine.plugins()[0].allowed);
    assert!(engine.set_plugin_enabled("blocked", true).is_err());
    assert!(engine.set_plugin_enabled("unknown", true).is_err());
    engine.tick(Instant::now());
    assert!(engine.devices().is_empty());
    assert!(!engine.has_hardware_plugins());
}

/// Same controller and limits (ignores engine-owned runtime attachments).
fn same_request(
    a: &crate::cooling_sessions::StartRequest,
    b: &crate::cooling_sessions::StartRequest,
) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}
