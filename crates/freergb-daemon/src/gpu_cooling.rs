//! GPU fan control with guaranteed return to the driver's automatic mode.
//!
//! Backends: NVIDIA through NVML (shipped with the driver, loaded at runtime
//! from the system directory; nothing is bundled), and a simulated backend for
//! tests, AMD on Windows through ADLX (`freergb-gpu-adlx`, same rules). AMD on
//! Linux is covered by the generic `amdgpu` hwmon headers in `hwmon.rs`; Intel
//! Arc control is not implemented (read-only temperatures via LHM/hwmon).
//!
//! Invariants, mirroring the motherboard providers:
//! * a fan id is journaled durably (fsync + atomic rename) *before* the first
//!   write; the guard process (`fan_guard.rs`) hands journaled fans back to
//!   driver auto when the daemon crashes or hangs, and the next start does so
//!   again; no journal (no state dir, I/O error) means no control;
//! * an entry leaves the journal only after a successful release: failed
//!   returns, unknown fans and unreadable journals stay unresolved and block
//!   new acquisition of that fan until recovery is proven;
//! * release, pause, daemon shutdown (`Drop`) and every write fault restore
//!   driver auto;
//! * assignments are saved and resume at the next start, but only with an accepted
//!   safety notice; only `release_and_forget` removes them;
//! * duty never goes below the fan's floor (40% or the driver minimum);
//! * a missing/stale/fail-safe composite output means 100%.
use crate::composite_feed::CompositeFeed;
use crate::fan_guard::{GuardLink, Source, RETAKE_GAP};
use crate::gpu_temps::{gpu_of, GpuTemps, Reader};
use crate::quiet::{Fans, Quiet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const FAN_FLOOR: f32 = freergb_control::fan_support::SAFE_FAN_FLOOR as f32;
const MAX_ASSIGNMENTS: usize = 16;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GpuFan {
    /// Stable across restarts: `<backend>:<gpu uuid>/fan<N>`.
    pub id: String,
    pub vendor: &'static str,
    pub gpu_name: String,
    pub index: u32,
    pub duty_percent: Option<f32>,
    pub controllable: bool,
    /// Why control is unavailable, when it is.
    pub reason: Option<String>,
    pub min_percent: f32,
}

/// One vendor API. All calls are synchronous and bounded by the driver.
pub trait GpuBackend: Send {
    fn name(&self) -> &'static str;
    fn discover(&mut self) -> Vec<GpuFan>;
    fn take_control(&mut self, fan_id: &str) -> Result<(), String>;
    fn set_duty(&mut self, fan_id: &str, percent: f32) -> Result<(), String>;
    /// Hands the fan back to the driver's automatic policy.
    fn release(&mut self, fan_id: &str) -> Result<(), String>;
    /// Read-only temperature access for the polling thread. Without one, and
    /// after failed reads, Manual duty is forced to 100%.
    fn temperature_reader(&self) -> Option<Reader> {
        None
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum GpuMode {
    Manual {
        percent: f32,
    },
    /// Follows a composite curve output (`cooling.curve_set`).
    Composite {
        output: String,
    },
}

/// `deny_unknown_fields` does not work together with `flatten` (it rejects
/// `mode` itself); unknown fields are refused by `GpuMode`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct GpuAssignment {
    pub fan_id: String,
    #[serde(flatten)]
    pub mode: GpuMode,
}

/// Write-temp, fsync, atomic rename, best-effort directory fsync.
pub(crate) fn durable_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent().and_then(|d| std::fs::File::open(d).ok()) {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[derive(Default, Deserialize, Serialize)]
struct Journal {
    version: u32,
    fans: Vec<String>,
}

/// The user's assignments (`gpu-cooling.json`).
#[derive(Default, Deserialize, Serialize)]
struct Config {
    version: u32,
    assignments: Vec<GpuAssignment>,
}

pub(crate) fn journal_file(state_dir: &std::path::Path) -> PathBuf {
    state_dir.join("gpu-control-journal.json")
}

/// Journal content for the guard process, which never modifies the file.
pub(crate) fn parse_journal(bytes: &[u8]) -> Option<Vec<String>> {
    serde_json::from_slice::<Journal>(bytes)
        .ok()
        .map(|j| j.fans)
}

struct Active {
    /// Returned to driver auto because no guard process was available.
    unguarded: bool,
    backend: usize,
    assignment: GpuAssignment,
    applied: Option<f32>,
    /// Manual duty is honoured only with a fresh temperature and a live loop.
    interlock: freergb_control::manual_interlock::ManualInterlock,
    interlocked: Option<freergb_control::manual_interlock::InterlockReason>,
}

#[derive(Default)]
pub struct GpuCooling {
    backends: Vec<Box<dyn GpuBackend>>,
    fans: Vec<(usize, GpuFan)>,
    active: BTreeMap<String, Active>,
    /// What the user assigned, including fans that are missing or faulted now.
    saved: BTreeMap<String, GpuAssignment>,
    faults: BTreeMap<String, String>,
    /// Fans whose return to driver auto is not proven; kept in the journal.
    unresolved: BTreeSet<String>,
    /// Set when a present journal could not be read: all acquisition blocked.
    journal_fault: Option<String>,
    state_dir: Option<PathBuf>,
    paused: bool,
    started: bool,
    epoch: Option<Instant>,
    /// Independent guard process; `None` only without a daemon (tests).
    guard: Option<Arc<GuardLink>>,
    last_tick: Option<Instant>,
    quiet: Quiet,
    pub temps: GpuTemps,
}

impl GpuCooling {
    pub fn new(backends: Vec<Box<dyn GpuBackend>>, state_dir: Option<PathBuf>) -> Self {
        let mut gpu = Self::default();
        gpu.backends = backends;
        gpu.state_dir = state_dir;
        gpu
    }

    /// From now on fans are only taken while this guard answers.
    pub fn set_guard(&mut self, guard: Arc<GuardLink>) {
        self.guard = Some(guard);
    }

    pub fn set_quiet(&mut self, quiet: Quiet) {
        self.quiet = quiet;
    }

    /// What quiet mode needs to know; fans fixed at 100 % keep their speed.
    pub fn quiet_fans(&self) -> Fans {
        let assignments: Vec<&GpuAssignment> =
            self.active.values().map(|a| &a.assignment).collect();
        let mut fans = Fans {
            key: json!([self.paused, assignments]).to_string(),
            ..Fans::default()
        };
        if self.paused {
            return fans;
        }
        for assignment in assignments {
            match &assignment.mode {
                GpuMode::Manual { percent } if *percent >= 100.0 => continue,
                GpuMode::Manual { .. } => {}
                GpuMode::Composite { output } => fans.outputs.push(output.clone()),
            }
            fans.count += 1;
        }
        fans
    }

    /// Production backends available on this platform (none fail hard).
    pub fn platform_backends() -> Vec<Box<dyn GpuBackend>> {
        let mut out: Vec<Box<dyn GpuBackend>> = Vec::new();
        #[cfg(feature = "cooling-fixture")]
        if let Some(dir) = std::env::var_os("FREERGB_SIM_GPU_DIR") {
            return vec![Box::new(file_simulated::FileGpu(dir.into()))];
        }
        match nvml::Nvml::load() {
            Ok(nvml) => out.push(Box::new(nvml)),
            Err(error) => tracing::debug!(%error, "NVML not available; no NVIDIA fan control"),
        }
        match adlx::Adlx::load() {
            Ok(adlx) => out.push(Box::new(adlx)),
            Err(error) => {
                tracing::debug!(%error, "ADLX not available; no AMD fan control on Windows")
            }
        }
        out
    }

    fn journal_path(&self) -> Option<PathBuf> {
        self.state_dir.as_deref().map(journal_file)
    }

    /// Persists active + unresolved fans. An empty set removes the file.
    /// Failure is returned so callers can refuse hardware access.
    fn write_journal(&self) -> Result<(), String> {
        let fans: BTreeSet<String> = self
            .active
            .keys()
            .chain(self.unresolved.iter())
            .cloned()
            .collect();
        let Some(path) = self.journal_path() else {
            return if fans.is_empty() {
                Ok(())
            } else {
                Err("no state directory: durable GPU recovery journal unavailable".into())
            };
        };
        let result = if fans.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let journal = Journal {
                version: 1,
                fans: fans.into_iter().collect(),
            };
            serde_json::to_vec(&journal)
                .map_err(std::io::Error::other)
                .and_then(|bytes| durable_write(&path, &bytes))
        };
        result.map_err(|error| {
            tracing::error!(%error, "GPU control journal not durable");
            format!("GPU recovery journal not durable: {error}")
        })
    }

    /// Releases fans a crashed daemon left in manual mode, then discovers.
    /// Entries stay journaled until their release succeeds.
    pub fn start(&mut self) {
        self.started = true;
        // Before the first sample, so none can look newer than it is.
        self.epoch = Some(Instant::now());
        self.rescan();
        self.start_temperatures();
        let Some(path) = self.journal_path() else {
            return;
        };
        match std::fs::read(&path) {
            Ok(bytes) => {
                match Some(bytes)
                    .filter(|b| b.len() <= 64 * 1024)
                    .and_then(|b| serde_json::from_slice::<Journal>(&b).ok())
                {
                    Some(journal) => self.unresolved.extend(journal.fans),
                    None => {
                        // Keep the evidence; refuse control until a human looks.
                        let mut kept = path.clone();
                        kept.set_extension("json.corrupt");
                        let _ = std::fs::rename(&path, &kept);
                        self.journal_fault = Some(format!(
                            "GPU recovery journal unreadable (kept as {})",
                            kept.display()
                        ));
                        tracing::error!("GPU recovery journal unreadable; GPU control blocked");
                        return;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.journal_fault = Some(format!("GPU recovery journal unreadable: {error}"));
                return;
            }
        }
        self.retry_unresolved();
        if let Err(error) = self.write_journal() {
            self.journal_fault = Some(error);
        }
    }

    fn config_path(&self) -> Option<PathBuf> {
        self.state_dir
            .as_deref()
            .map(|d| d.join("gpu-cooling.json"))
    }

    /// Reads the saved assignments and, with `allowed` (safety notice accepted),
    /// takes those fans again. A fan that cannot be taken keeps its assignment
    /// for the next start and shows the reason as its fault.
    pub fn resume(&mut self, allowed: bool) {
        let Some(bytes) = self.config_path().and_then(|p| std::fs::read(p).ok()) else {
            return;
        };
        // An unreadable file means driver auto, the careful default.
        let config = match serde_json::from_slice::<Config>(&bytes) {
            Ok(config) if config.version == 1 => config,
            _ => {
                tracing::warn!("saved GPU fan assignments unreadable; fans stay in driver auto");
                return;
            }
        };
        for assignment in config.assignments.into_iter().take(MAX_ASSIGNMENTS) {
            let id = assignment.fan_id.clone();
            self.saved.insert(id.clone(), assignment.clone());
            if !allowed {
                continue;
            }
            if let Err(error) = self.take(assignment) {
                tracing::warn!(fan = %id, %error, "saved GPU fan assignment not resumed");
                self.faults.insert(id, format!("not resumed: {error}"));
            }
        }
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = self.config_path() else {
            return Ok(());
        };
        let result = if self.saved.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let config = Config {
                version: 1,
                assignments: self.saved.values().cloned().collect(),
            };
            serde_json::to_vec_pretty(&config)
                .map_err(std::io::Error::other)
                .and_then(|bytes| durable_write(&path, &bytes))
        };
        result.map_err(|error| format!("GPU fan assignments not saved: {error}"))
    }

    fn start_temperatures(&mut self) {
        for (index, backend) in self.backends.iter().enumerate() {
            let gpus: BTreeMap<String, String> = self
                .fans
                .iter()
                .filter(|(i, fan)| *i == index && fan.controllable)
                .map(|(_, fan)| (gpu_of(&fan.id).to_owned(), fan.gpu_name.clone()))
                .collect();
            if let Some(reader) = backend.temperature_reader() {
                self.temps.start(gpus.into_iter().collect(), reader);
            }
        }
    }

    /// Tries to return every unresolved fan; only successes leave the set.
    fn retry_unresolved(&mut self) {
        for fan_id in self.unresolved.clone() {
            let Some(backend) = self.backend_of(&fan_id) else {
                continue;
            };
            match self.backends[backend].release(&fan_id) {
                Ok(()) => {
                    self.unresolved.remove(&fan_id);
                }
                Err(error) => tracing::warn!(%fan_id, %error, "journaled GPU fan not released"),
            }
        }
    }

    pub fn rescan(&mut self) {
        self.fans = self
            .backends
            .iter_mut()
            .enumerate()
            .flat_map(|(i, b)| b.discover().into_iter().map(move |f| (i, f)))
            .collect();
    }

    fn backend_of(&self, fan_id: &str) -> Option<usize> {
        self.fans
            .iter()
            .find(|(_, f)| f.id == fan_id)
            .map(|(i, _)| *i)
    }

    fn floor(&self, fan_id: &str) -> f32 {
        self.fans
            .iter()
            .find(|(_, f)| f.id == fan_id)
            .map_or(100.0, |(_, f)| f.min_percent.max(FAN_FLOOR))
    }

    /// Takes a fan and remembers the assignment for the next start.
    pub fn assign(&mut self, assignment: GpuAssignment) -> Result<(), String> {
        self.take(assignment.clone())?;
        self.saved.insert(assignment.fan_id.clone(), assignment);
        self.save()
    }

    fn take(&mut self, assignment: GpuAssignment) -> Result<(), String> {
        let (backend, fan) = self
            .fans
            .iter()
            .find(|(_, f)| f.id == assignment.fan_id)
            .cloned()
            .ok_or("unknown GPU fan; see cooling.gpu.list")?;
        if !fan.controllable {
            return Err(fan
                .reason
                .unwrap_or_else(|| "GPU fan is not controllable".into()));
        }
        let floor = self.floor(&fan.id);
        match &assignment.mode {
            GpuMode::Manual { percent }
                if !percent.is_finite() || *percent < floor || *percent > 100.0 =>
            {
                return Err(format!("percent must be {floor}..100"));
            }
            GpuMode::Composite { output } if output.is_empty() || output.len() > 64 => {
                return Err("composite output name required".into());
            }
            _ => {}
        }
        if !self.active.contains_key(&fan.id) {
            if let Some(fault) = &self.journal_fault {
                return Err(fault.clone());
            }
            if self.active.len() >= MAX_ASSIGNMENTS {
                return Err("too many GPU fan assignments".into());
            }
            if self.guard.as_ref().is_some_and(|g| !g.ready()) {
                return Err("The fan guard process is not running; retry in a few seconds".into());
            }
            if self.unresolved.contains(&fan.id) {
                self.retry_unresolved();
                self.write_journal()?;
                if self.unresolved.contains(&fan.id) {
                    return Err("previous return to driver auto is unresolved; retry later".into());
                }
            }
            // Journal first and durably: a crash between take_control and the
            // next tick must still be recoverable. No journal, no hardware access.
            self.active.insert(
                fan.id.clone(),
                Active {
                    unguarded: false,
                    backend,
                    assignment: assignment.clone(),
                    applied: None,
                    interlock: Default::default(),
                    interlocked: None,
                },
            );
            if let Err(error) = self.write_journal() {
                self.active.remove(&fan.id);
                return Err(error);
            }
            if !self.paused {
                if let Err(error) = self.backends[backend].take_control(&fan.id) {
                    self.active.remove(&fan.id);
                    if self.backends[backend].release(&fan.id).is_err() {
                        self.unresolved.insert(fan.id.clone());
                    }
                    let _ = self.write_journal();
                    return Err(error);
                }
            }
        }
        self.faults.remove(&fan.id);
        if let Some(active) = self.active.get_mut(&fan.id) {
            active.assignment = assignment;
        }
        Ok(())
    }

    /// The user gives one fan (or all with `None`) back for good.
    pub fn release_and_forget(&mut self, fan_id: Option<&str>) -> Result<usize, String> {
        self.saved.retain(|id, _| fan_id.is_some_and(|f| f != id));
        let saved = self.save();
        let released = self.release(fan_id)?;
        saved.map(|()| released)
    }

    /// Returns one fan (or all with `None`) to driver auto until the next start.
    pub fn release(&mut self, fan_id: Option<&str>) -> Result<usize, String> {
        let ids: Vec<String> = match fan_id {
            Some(id) => self.active.keys().filter(|k| *k == id).cloned().collect(),
            None => self.active.keys().cloned().collect(),
        };
        let mut errors = Vec::new();
        for id in &ids {
            if let Some(active) = self.active.remove(id) {
                if let Err(e) = self.backends[active.backend].release(id) {
                    self.unresolved.insert(id.clone());
                    errors.push(format!("{id}: {e}"));
                }
            }
        }
        if let Err(e) = self.write_journal() {
            errors.push(e);
        }
        if errors.is_empty() {
            Ok(ids.len())
        } else {
            Err(errors.join("; "))
        }
    }

    /// Pause hands every fan to the driver without forgetting assignments.
    pub fn set_paused(&mut self, paused: bool) -> Result<bool, String> {
        if paused == self.paused {
            return Ok(paused);
        }
        self.paused = paused;
        let mut errors = Vec::new();
        for (id, active) in &mut self.active {
            let backend = &mut self.backends[active.backend];
            let result = if paused {
                backend.release(id)
            } else {
                backend.take_control(id)
            };
            active.applied = None;
            if let Err(e) = result {
                errors.push(format!("{id}: {e}"));
            }
        }
        if errors.is_empty() {
            Ok(paused)
        } else {
            Err(errors.join("; "))
        }
    }

    /// One control step (called every second). A failed write releases that
    /// fan to driver auto and records a fault.
    pub fn tick(&mut self, feed: &CompositeFeed, now: Instant) {
        let Some(guard) = self.guard.clone() else {
            return self.control_step(feed, now, false);
        };
        // Before the first write: the guard stops returning fans we take back.
        guard.beat(Source::Gpu);
        // Not `now`: it may predate a long wait for the engine lock.
        let gap = self
            .last_tick
            .replace(Instant::now())
            .is_some_and(|at| at.elapsed() >= RETAKE_GAP);
        if guard.lost() {
            self.return_unguarded();
        } else {
            self.control_step(feed, now, gap);
        }
        guard.beat(Source::Gpu);
    }

    /// Without a guard nobody could return the fans after a hang, so they go
    /// back to driver auto now. Assignments resume with the next guard.
    fn return_unguarded(&mut self) {
        if self.paused {
            return;
        }
        for (id, active) in &mut self.active {
            if active.unguarded {
                continue;
            }
            match self.backends[active.backend].release(id) {
                Ok(()) => {
                    active.unguarded = true;
                    active.applied = None;
                }
                Err(error) => tracing::error!(fan = %id, %error, "unguarded GPU fan not released"),
            }
        }
    }

    /// `retake`: the guard may have returned the fans since the last step.
    fn control_step(&mut self, feed: &CompositeFeed, now: Instant, retake: bool) {
        if self.paused {
            return;
        }
        let ids: Vec<String> = self.active.keys().cloned().collect();
        let epoch = *self.epoch.get_or_insert(now);
        let since_epoch = |at: Instant| at.saturating_duration_since(epoch).as_millis() as u64;
        let mono = since_epoch(now);
        for id in ids {
            let floor = self.floor(&id);
            let active = self.active.get_mut(&id).expect("listed above");
            let backend = &mut self.backends[active.backend];
            let target = match &active.assignment.mode {
                GpuMode::Manual { percent } => {
                    // Backend-independent safety: missing/stale/critical
                    // temperature or a stalled loop forces 100%.
                    if let Some((at, sample)) = self.temps.sample(gpu_of(&id)) {
                        let celsius = sample.interlock_c();
                        active.interlock.observe(since_epoch(at), celsius);
                    }
                    let decision = active
                        .interlock
                        .evaluate(self.quiet.duty(*percent, floor), mono);
                    active.interlocked = decision.interlock;
                    decision.duty_percent
                }
                GpuMode::Composite { output } => self.quiet.duty(feed.duty(output, now), floor),
            }
            .clamp(floor, 100.0);
            let retaken = if retake || active.unguarded {
                backend.take_control(&id)
            } else {
                Ok(())
            };
            active.unguarded = false;
            match retaken.and_then(|()| backend.set_duty(&id, target)) {
                Ok(()) => active.applied = Some(target),
                Err(error) => {
                    let released = backend.release(&id);
                    if released.is_err() {
                        self.unresolved.insert(id.clone());
                    }
                    self.active.remove(&id);
                    let message = match released {
                        Ok(()) => format!("write failed, returned to driver auto: {error}"),
                        Err(e) => format!("write failed ({error}); release failed: {e}"),
                    };
                    tracing::warn!(fan = %id, %message, "GPU fan fault");
                    self.faults.insert(id, message);
                    let _ = self.write_journal();
                }
            }
        }
    }

    pub fn view(&self) -> Value {
        let fans: Vec<Value> = self
            .fans
            .iter()
            .map(|(_, f)| {
                let active = self.active.get(&f.id);
                json!({
                    "fan": f,
                    "floor_percent": self.floor(&f.id),
                    "assignment": active.map(|a| &a.assignment),
                    "saved": self.saved.get(&f.id),
                    "temperature_c": self.temps.fresh(gpu_of(&f.id)).interlock_c(),
                    "applied_percent": active.and_then(|a| a.applied),
                    "unguarded": active.is_some_and(|a| a.unguarded),
                    "interlock": active.and_then(|a| a.interlocked),
                    "fault": self.faults.get(&f.id),
                })
            })
            .collect();
        json!({
            "started": self.started,
            "paused": self.paused,
            "guard": self.guard.as_ref().map(|g| g.status()),
            "backends": self.backends.iter().map(|b| b.name()).collect::<Vec<_>>(),
            "fans": fans,
        })
    }
}

impl Drop for GpuCooling {
    fn drop(&mut self) {
        if let Err(error) = self.release(None) {
            tracing::warn!(%error, "GPU fans not released on shutdown");
        }
    }
}

/// Deterministic in-memory backend for tests and `--simulate`-style demos.
pub mod simulated {
    use super::*;
    use crate::gpu_temps::GpuTemperatures;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct SimFan {
        pub manual: bool,
        pub duty: f32,
        pub fail_writes: bool,
        pub writes: u32,
        /// Simulated GPU temperature; `None` models a missing sensor.
        pub temp_c: Option<f32>,
    }

    /// Shared state so a test can inspect fans after the controller is dropped.
    #[derive(Clone, Default)]
    pub struct SimulatedGpu(pub Arc<Mutex<BTreeMap<String, SimFan>>>);

    impl SimulatedGpu {
        pub fn with_fans(ids: &[&str]) -> Self {
            let sim = Self::default();
            for id in ids {
                sim.0.lock().unwrap().insert(
                    (*id).into(),
                    SimFan {
                        duty: 30.0,
                        temp_c: Some(45.0),
                        ..SimFan::default()
                    },
                );
            }
            sim
        }
        pub fn fan(&self, id: &str) -> SimFan {
            self.0.lock().unwrap()[id].clone()
        }
        fn with<T>(
            &self,
            id: &str,
            f: impl FnOnce(&mut SimFan) -> Result<T, String>,
        ) -> Result<T, String> {
            let mut fans = self.0.lock().unwrap();
            f(fans.get_mut(id).ok_or("no such simulated fan")?)
        }
    }

    impl GpuBackend for SimulatedGpu {
        fn name(&self) -> &'static str {
            "simulated"
        }
        fn discover(&mut self) -> Vec<GpuFan> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, (id, f))| GpuFan {
                    id: id.clone(),
                    vendor: "simulated",
                    gpu_name: "Simulated GPU".into(),
                    index: i as u32,
                    duty_percent: Some(f.duty),
                    controllable: true,
                    reason: None,
                    min_percent: 30.0,
                })
                .collect()
        }
        fn take_control(&mut self, id: &str) -> Result<(), String> {
            self.with(id, |f| {
                f.manual = true;
                Ok(())
            })
        }
        fn set_duty(&mut self, id: &str, percent: f32) -> Result<(), String> {
            self.with(id, |f| {
                if f.fail_writes || !f.manual {
                    return Err("simulated write failure".into());
                }
                f.duty = percent;
                f.writes += 1;
                Ok(())
            })
        }
        fn release(&mut self, id: &str) -> Result<(), String> {
            self.with(id, |f| {
                f.manual = false;
                f.duty = 30.0;
                Ok(())
            })
        }
        fn temperature_reader(&self) -> Option<Reader> {
            let fans = self.0.clone();
            Some(Box::new(move |gpu| GpuTemperatures {
                core_c: fans
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(id, _)| gpu_of(id) == gpu)
                    .and_then(|(_, fan)| fan.temp_c),
                hotspot_c: None,
            }))
        }
    }
}

/// GPU fans in a directory, shared by real processes in the guard tests. A file
/// `fanN` holds `auto` or `manual <percent>`; while `block` exists a duty write
/// hangs like a stuck driver call.
#[cfg(feature = "cooling-fixture")]
mod file_simulated {
    use super::{GpuBackend, GpuFan, Reader};
    use crate::gpu_temps::GpuTemperatures;
    use std::path::PathBuf;

    pub struct FileGpu(pub PathBuf);

    impl FileGpu {
        fn write(&self, id: &str, value: &str) -> Result<(), String> {
            let name = id.strip_prefix("sim:").ok_or("unknown fan")?;
            std::fs::write(self.0.join(name), value).map_err(|e| e.to_string())
        }
    }

    impl GpuBackend for FileGpu {
        fn name(&self) -> &'static str {
            "simulated"
        }
        fn discover(&mut self) -> Vec<GpuFan> {
            (0..2)
                .map(|index| GpuFan {
                    id: format!("sim:fan{index}"),
                    vendor: "simulated",
                    gpu_name: "Simulated GPU".into(),
                    index,
                    duty_percent: None,
                    controllable: true,
                    reason: None,
                    min_percent: 30.0,
                })
                .collect()
        }
        fn take_control(&mut self, id: &str) -> Result<(), String> {
            self.write(id, "manual 100")
        }
        fn set_duty(&mut self, id: &str, percent: f32) -> Result<(), String> {
            while self.0.join("block").exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            self.write(id, &format!("manual {percent}"))
        }
        fn release(&mut self, id: &str) -> Result<(), String> {
            self.write(id, "auto")
        }
        fn temperature_reader(&self) -> Option<Reader> {
            Some(Box::new(|_| GpuTemperatures {
                core_c: Some(45.0),
                hotspot_c: None,
            }))
        }
    }
}

fn lock<T>(api: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    api.lock().unwrap_or_else(|e| e.into_inner())
}

/// NVIDIA Management Library adapter. The FFI lives in `freergb-gpu-nvml` so
/// this crate keeps `unsafe_code = "forbid"`.
mod nvml {
    use super::{lock, GpuBackend, GpuFan, Reader};
    use crate::gpu_temps::GpuTemperatures;
    use std::sync::{Arc, Mutex};

    /// Shared with the temperature thread. If a read hangs, the next fan write
    /// waits here, the heartbeat stops and the fan guard returns the fans.
    pub struct Nvml(Arc<Mutex<freergb_gpu_nvml::Nvml>>);

    impl Nvml {
        pub fn load() -> Result<Self, String> {
            freergb_gpu_nvml::Nvml::load().map(|api| Self(Arc::new(Mutex::new(api))))
        }
    }

    impl GpuBackend for Nvml {
        fn name(&self) -> &'static str {
            "nvml"
        }
        fn discover(&mut self) -> Vec<GpuFan> {
            lock(&self.0)
                .discover()
                .into_iter()
                .map(|f| GpuFan {
                    id: f.id,
                    vendor: "nvidia",
                    gpu_name: f.gpu_name,
                    index: f.index,
                    duty_percent: f.duty_percent,
                    controllable: f.controllable,
                    reason: f.reason,
                    min_percent: f.min_percent,
                })
                .collect()
        }
        fn take_control(&mut self, id: &str) -> Result<(), String> {
            lock(&self.0).take_control(id)
        }
        fn set_duty(&mut self, id: &str, percent: f32) -> Result<(), String> {
            lock(&self.0).set_duty(id, percent)
        }
        fn release(&mut self, id: &str) -> Result<(), String> {
            lock(&self.0).release(id)
        }
        fn temperature_reader(&self) -> Option<Reader> {
            let api = self.0.clone();
            Some(Box::new(move |gpu| GpuTemperatures {
                core_c: lock(&api).temperature_c(gpu),
                hotspot_c: None,
            }))
        }
    }
}

/// AMD ADLX adapter (Windows). The FFI lives in `freergb-gpu-adlx`. ADLX is
/// the control path for AMD GPUs; LHM `/gpu-amd/*/control` stays read-only
/// (docs/COOLING_SOURCES_GPU.md).
mod adlx {
    use super::{lock, GpuBackend, GpuFan, Reader};
    use crate::gpu_temps::GpuTemperatures;
    use std::sync::{Arc, Mutex};

    /// Shared with the temperature thread. If a read hangs, the next fan write
    /// waits here, the heartbeat stops and the fan guard returns the fans.
    pub struct Adlx(Arc<Mutex<freergb_gpu_adlx::Adlx>>);

    impl Adlx {
        pub fn load() -> Result<Self, String> {
            freergb_gpu_adlx::Adlx::load().map(|api| Self(Arc::new(Mutex::new(api))))
        }
    }

    impl GpuBackend for Adlx {
        fn name(&self) -> &'static str {
            "adlx"
        }
        fn discover(&mut self) -> Vec<GpuFan> {
            lock(&self.0)
                .discover()
                .into_iter()
                .map(|f| GpuFan {
                    id: f.id,
                    vendor: "amd",
                    gpu_name: f.gpu_name,
                    index: f.index,
                    duty_percent: f.duty_percent,
                    controllable: f.controllable,
                    reason: f.reason,
                    min_percent: f.min_percent,
                })
                .collect()
        }
        fn take_control(&mut self, id: &str) -> Result<(), String> {
            lock(&self.0).take_control(id)
        }
        fn set_duty(&mut self, id: &str, percent: f32) -> Result<(), String> {
            lock(&self.0).set_duty(id, percent)
        }
        fn release(&mut self, id: &str) -> Result<(), String> {
            lock(&self.0).release(id)
        }
        fn temperature_reader(&self) -> Option<Reader> {
            let api = self.0.clone();
            Some(Box::new(move |gpu| {
                let sample = lock(&api).gpu_sensors(gpu);
                GpuTemperatures {
                    core_c: sample
                        .as_ref()
                        .and_then(|s| s.temperature_c)
                        .map(|c| c as f32),
                    hotspot_c: sample.and_then(|s| s.hotspot_c).map(|c| c as f32),
                }
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::simulated::SimulatedGpu;
    use super::*;
    use freergb_control::curves::CurveOutput;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("freergb-gpu-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn controller(sim: &SimulatedGpu, state: &std::path::Path) -> GpuCooling {
        let mut gpu = GpuCooling::new(vec![Box::new(sim.clone())], Some(state.into()));
        gpu.start();
        // Tests set samples with their own clock instead of the polling thread.
        gpu.temps = GpuTemps::default();
        gpu
    }

    fn manual(percent: f32) -> GpuAssignment {
        GpuAssignment {
            fan_id: "sim:gpu0/fan0".into(),
            mode: GpuMode::Manual { percent },
        }
    }

    #[test]
    fn quiet_mode_slows_gpu_fans_but_never_a_fail_safe() {
        let state = dir("quiet");
        let id = "sim:gpu0/fan0";
        let sim = SimulatedGpu::with_fans(&[id]);
        let mut gpu = controller(&sim, &state);
        let now = Instant::now();
        gpu.set_quiet(Quiet::running());
        gpu.assign(manual(70.0)).unwrap();
        assert_eq!(gpu.quiet_fans().count, 1);
        // No temperature yet: the interlock wins over quiet mode.
        gpu.tick(&CompositeFeed::default(), now);
        assert_eq!(sim.fan(id).duty, 100.0);
        gpu.temps.set_for_test("sim:gpu0", now, Some(50.0));
        gpu.tick(&CompositeFeed::default(), now);
        assert_eq!(sim.fan(id).duty, 40.0);

        let feed = CompositeFeed::default();
        gpu.assign(GpuAssignment {
            fan_id: id.into(),
            mode: GpuMode::Composite {
                output: "Mix".into(),
            },
        })
        .unwrap();
        assert_eq!(gpu.quiet_fans().outputs, ["Mix"]);
        gpu.tick(&feed, now);
        assert_eq!(sim.fan(id).duty, 100.0, "missing composite output");
        let output = CurveOutput {
            percent: 65.0,
            failsafe: false,
        };
        feed.publish([("Mix".into(), output)].into(), now);
        gpu.tick(&feed, now);
        assert_eq!(sim.fan(id).duty, 40.0);
        gpu.set_quiet(Quiet::default());
        gpu.tick(&feed, now);
        assert_eq!(sim.fan(id).duty, 65.0);
        drop(gpu);
        assert!(!sim.fan(id).manual);
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn assignments_parse_as_documented_and_refuse_unknown_fields() {
        let parse = |v: Value| serde_json::from_value::<GpuAssignment>(v);
        let value = json!({"fan_id": "sim:gpu0/fan0", "mode": "manual", "percent": 60.0});
        assert_eq!(parse(value).unwrap(), manual(60.0));
        assert!(parse(json!({"fan_id": "a", "mode": "composite", "output": "gpu"})).is_ok());
        assert!(parse(json!({"fan_id": "a", "mode": "manual", "percent": 60.0, "x": 1})).is_err());
        assert!(parse(json!({"mode": "manual", "percent": 60.0})).is_err());
    }

    #[test]
    fn take_set_and_release_return_to_driver_auto() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let state = dir("release");
        let mut gpu = controller(&sim, &state);
        assert!(gpu.assign(manual(20.0)).is_err(), "below floor is rejected");
        gpu.assign(manual(65.0)).unwrap();
        assert!(sim.fan("sim:gpu0/fan0").manual);
        assert_eq!(duty_after_tick(&mut gpu, &sim, Instant::now()), 65.0);
        assert!(state.join("gpu-control-journal.json").exists());
        assert_eq!(gpu.release(None).unwrap(), 1);
        assert!(!sim.fan("sim:gpu0/fan0").manual);
    }

    #[test]
    fn composite_missing_or_failsafe_means_full_duty() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = controller(&sim, &dir("composite"));
        gpu.assign(GpuAssignment {
            fan_id: "sim:gpu0/fan0".into(),
            mode: GpuMode::Composite {
                output: "gpu".into(),
            },
        })
        .unwrap();
        let feed = CompositeFeed::default();
        let now = Instant::now();
        gpu.tick(&feed, now);
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 100.0);
        feed.publish(
            [(
                "gpu".into(),
                CurveOutput {
                    percent: 10.0,
                    failsafe: false,
                },
            )]
            .into(),
            now,
        );
        gpu.tick(&feed, now);
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 40.0, "floor applies");
        feed.publish(
            [(
                "gpu".into(),
                CurveOutput {
                    percent: 55.0,
                    failsafe: false,
                },
            )]
            .into(),
            now,
        );
        gpu.tick(&feed, now);
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 55.0);
        feed.publish(
            [(
                "gpu".into(),
                CurveOutput {
                    percent: 55.0,
                    failsafe: true,
                },
            )]
            .into(),
            now,
        );
        gpu.tick(&feed, now);
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 100.0);
    }

    #[test]
    fn write_fault_releases_and_records() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = controller(&sim, &dir("fault"));
        gpu.assign(manual(50.0)).unwrap();
        sim.0
            .lock()
            .unwrap()
            .get_mut("sim:gpu0/fan0")
            .unwrap()
            .fail_writes = true;
        gpu.tick(&CompositeFeed::default(), Instant::now());
        assert!(!sim.fan("sim:gpu0/fan0").manual);
        let view = gpu.view();
        assert!(view["fans"][0]["fault"]
            .as_str()
            .unwrap()
            .contains("driver auto"));
        assert!(view["fans"][0]["assignment"].is_null());
    }

    #[test]
    fn shutdown_and_pause_release_and_crash_journal_recovers() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0", "sim:gpu0/fan1"]);
        let state = dir("crash");
        let mut gpu = controller(&sim, &state);
        gpu.assign(manual(70.0)).unwrap();
        gpu.set_paused(true).unwrap();
        assert!(!sim.fan("sim:gpu0/fan0").manual);
        gpu.set_paused(false).unwrap();
        assert!(sim.fan("sim:gpu0/fan0").manual);
        drop(gpu);
        assert!(!sim.fan("sim:gpu0/fan0").manual, "drop releases");

        // Crash: controller leaks without Drop, fan stays manual.
        let mut gpu = controller(&sim, &state);
        gpu.assign(manual(70.0)).unwrap();
        std::mem::forget(gpu);
        assert!(sim.fan("sim:gpu0/fan0").manual);
        let gpu = controller(&sim, &state);
        assert!(
            !sim.fan("sim:gpu0/fan0").manual,
            "next start releases journaled fan"
        );
        assert!(!state.join("gpu-control-journal.json").exists());
        drop(gpu);
    }

    #[test]
    fn assignments_survive_a_restart_until_the_user_releases_them() {
        let id = "sim:gpu0/fan0";
        let sim = SimulatedGpu::with_fans(&[id]);
        let state = dir("resume");
        let mut gpu = controller(&sim, &state);
        gpu.assign(manual(65.0)).unwrap();
        gpu.release(None).unwrap(); // As the daemon does at shutdown.
        drop(gpu);
        assert!(!sim.fan(id).manual);

        // Consent withdrawn or renewed notice: kept, but nothing is taken.
        let mut gpu = controller(&sim, &state);
        gpu.resume(false);
        assert!(!sim.fan(id).manual);
        assert_eq!(gpu.view()["fans"][0]["saved"]["percent"], 65.0);
        drop(gpu);

        let mut gpu = controller(&sim, &state);
        gpu.resume(true);
        assert!(sim.fan(id).manual);
        assert_eq!(duty_after_tick(&mut gpu, &sim, Instant::now()), 65.0);
        // A write fault ends control, but not the user's choice.
        sim.0.lock().unwrap().get_mut(id).unwrap().fail_writes = true;
        gpu.tick(&CompositeFeed::default(), Instant::now());
        assert!(!sim.fan(id).manual);
        drop(gpu);

        // The card is gone for one start; another change must not lose it.
        let other = SimulatedGpu::with_fans(&["sim:gpu1/fan0"]);
        let mut gpu = controller(&other, &state);
        gpu.resume(true);
        let mut assignment = manual(50.0);
        assignment.fan_id = "sim:gpu1/fan0".into();
        gpu.assign(assignment).unwrap();
        drop(gpu);

        sim.0.lock().unwrap().get_mut(id).unwrap().fail_writes = false;
        let mut gpu = controller(&sim, &state);
        gpu.resume(true);
        assert!(sim.fan(id).manual);
        assert_eq!(gpu.release_and_forget(None).unwrap(), 1);
        drop(gpu);
        let mut gpu = controller(&sim, &state);
        gpu.resume(true);
        assert!(!sim.fan(id).manual);
        assert!(!state.join("gpu-cooling.json").exists());
    }

    #[test]
    fn fans_are_only_controlled_while_a_guard_answers() {
        use std::time::Duration;
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = controller(&sim, &dir("guard"));
        let guard = GuardLink::fake(false);
        gpu.set_guard(guard.clone());
        assert!(gpu.assign(manual(60.0)).unwrap_err().contains("guard"));
        assert!(!sim.fan("sim:gpu0/fan0").manual);
        guard.set_fake(true, Duration::ZERO);
        gpu.assign(manual(60.0)).unwrap();
        assert_eq!(duty_after_tick(&mut gpu, &sim, Instant::now()), 60.0);
        guard.set_fake(false, crate::fan_guard::LOST_AFTER);
        gpu.tick(&CompositeFeed::default(), Instant::now());
        assert!(!sim.fan("sim:gpu0/fan0").manual);
        assert_eq!(gpu.view()["fans"][0]["unguarded"], true);
        guard.set_fake(true, Duration::ZERO);
        assert_eq!(duty_after_tick(&mut gpu, &sim, Instant::now()), 60.0);
        assert!(sim.fan("sim:gpu0/fan0").manual);
        // The guard returned the fan while this loop was hung.
        sim.clone().release("sim:gpu0/fan0").unwrap();
        gpu.last_tick = Instant::now().checked_sub(RETAKE_GAP);
        assert_eq!(duty_after_tick(&mut gpu, &sim, Instant::now()), 60.0);
        assert!(gpu.view()["fans"][0]["fault"].is_null());
    }

    fn duty_after_tick(gpu: &mut GpuCooling, sim: &SimulatedGpu, at: Instant) -> f32 {
        let celsius = sim.fan("sim:gpu0/fan0").temp_c;
        gpu.temps.set_for_test("sim:gpu0", at, celsius);
        gpu.tick(&CompositeFeed::default(), at);
        sim.fan("sim:gpu0/fan0").duty
    }

    fn set_temp(sim: &SimulatedGpu, value: Option<f32>) {
        sim.0
            .lock()
            .unwrap()
            .get_mut("sim:gpu0/fan0")
            .unwrap()
            .temp_c = value;
    }

    #[test]
    fn manual_interlock_forces_full_duty_without_a_trusted_sensor() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = controller(&sim, &dir("interlock"));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        gpu.assign(manual(60.0)).unwrap();
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(0)), 60.0);
        // Critical temperature.
        set_temp(&sim, Some(90.0));
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(1000)), 100.0);
        assert_eq!(gpu.view()["fans"][0]["interlock"], "critical");
        set_temp(&sim, Some(50.0));
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(2000)), 60.0);
        // Missing sensor reaches the safe state within the documented bound.
        set_temp(&sim, None);
        let bound =
            freergb_control::manual_interlock::ManualInterlock::default().worst_case_bound_ms(1000);
        let mut t = 2000;
        while duty_after_tick(&mut gpu, &sim, at(t)) < 100.0 {
            t += 1000;
            assert!(t - 2000 <= bound, "bound exceeded");
        }
        // A suspended loop (60 s gap) is safe until a fresh sample arrives.
        set_temp(&sim, Some(50.0));
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(t + 1000)), 60.0);
        set_temp(&sim, None);
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(t + 61_000)), 100.0);
        set_temp(&sim, Some(50.0));
        assert_eq!(duty_after_tick(&mut gpu, &sim, at(t + 62_000)), 60.0);
    }

    #[test]
    fn manual_duty_uses_the_polled_temperature_and_goes_full_when_it_stops() {
        use std::time::Duration;
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = GpuCooling::new(vec![Box::new(sim.clone())], Some(dir("polled")));
        gpu.start();
        gpu.assign(manual(60.0)).unwrap();
        let begun = Instant::now();
        while gpu.temps.sample("sim:gpu0").is_none() {
            assert!(begun.elapsed() < Duration::from_secs(5), "no sample");
            std::thread::sleep(Duration::from_millis(5));
        }
        let now = Instant::now();
        gpu.tick(&CompositeFeed::default(), now);
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 60.0);
        assert_eq!(gpu.view()["fans"][0]["temperature_c"], 45.0);
        // The driver hangs: the same old sample is offered again and again.
        gpu.temps = GpuTemps::default();
        gpu.temps.set_for_test("sim:gpu0", now, Some(45.0));
        for second in 1..=4 {
            gpu.tick(&CompositeFeed::default(), now + Duration::from_secs(second));
        }
        assert_eq!(sim.fan("sim:gpu0/fan0").duty, 100.0);
        assert_eq!(gpu.view()["fans"][0]["interlock"], "sensor_stale");
    }

    #[test]
    fn unknown_and_read_only_fans_are_refused() {
        let sim = SimulatedGpu::with_fans(&["sim:gpu0/fan0"]);
        let mut gpu = controller(&sim, &dir("unknown"));
        let mut a = manual(50.0);
        a.fan_id = "nope".into();
        assert!(gpu.assign(a).is_err());
        gpu.fans[0].1.controllable = false;
        gpu.fans[0].1.reason = Some("needs admin".into());
        assert_eq!(gpu.assign(manual(50.0)).unwrap_err(), "needs admin");
    }
}
