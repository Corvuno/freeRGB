//! Emergency fan guard: an independent process that returns Linux hwmon
//! headers and GPU fans to firmware/driver control when the daemon cannot.
//!
//! The daemon starts itself once more as `freergbd --fan-guard <state dir>
//! [hwmon] [gpu]` and keeps a pipe to it. The control loops count heartbeats;
//! a forwarding thread sends the counters every 250 ms. The guard acts when
//!
//! * the pipe closes (crash, kill, abort): immediately;
//! * a control loop's counter stops changing for [`HANG_TIMEOUT`] (frozen
//!   process, blocked driver call, deadlock): it returns that loop's fans and
//!   keeps them returned until the loop is alive again.
//!
//! What to return comes from the recovery journals written before the first
//! hardware write (`hwmon.rs`, `gpu_cooling.rs`). The guard only ever reads
//! them: a restarted daemon may already own the file. It never raises a duty
//! request of its own except 100 % for a header that refuses to return.
//!
//! The reverse direction is covered too: without a responding guard no new fan
//! is acquired, and after [`LOST_AFTER`] the daemon returns its fans itself
//! until a restarted guard answers.
//!
//! Not covered: a kernel or driver call that blocks for every process, both
//! processes being killed together, OS crash and power loss.
use crate::gpu_cooling::{self, GpuBackend};
use crate::hwmon::{self, Original};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// First argument that turns `freergbd` into the guard.
pub const GUARD_ARG: &str = "--fan-guard";
/// A control loop without progress for this long is hung. The loops run once
/// per second and may beat once more before they reach the blocked call, so the
/// worst case is this plus that second and the pipe and poll intervals.
pub const HANG_TIMEOUT: Duration = Duration::from_millis(2800);
#[cfg(test)]
const LOOP_PERIOD: Duration = Duration::from_secs(1);
/// The control loops take their fans back after a gap this long: the guard may
/// have returned them. Must stay below `HANG_TIMEOUT` minus the pipe interval.
pub const RETAKE_GAP: Duration = Duration::from_millis(2200);
/// The daemon returns its fans itself when no guard answered for this long.
pub const LOST_AFTER: Duration = Duration::from_secs(5);
const SEND_INTERVAL: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(200);
const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const RESPAWN_DELAY: Duration = Duration::from_secs(1);
/// Failed returns are retried for this long after the daemon is gone.
const RETRY_AFTER_EXIT: Duration = Duration::from_secs(10);
/// Repeat interval for GPU returns, which cannot be read back.
const GPU_REPEAT: Duration = Duration::from_secs(2);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Hwmon,
    Gpu,
}

// ---------------------------------------------------------------- daemon side

struct LinkState {
    ready: bool,
    /// When `ready` last changed.
    since: Instant,
    last_ack: Instant,
}

/// The daemon's handle to its guard process.
pub struct GuardLink {
    beats: [AtomicU64; 2],
    state: Mutex<LinkState>,
    stop: (Mutex<bool>, Condvar),
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl GuardLink {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            beats: Default::default(),
            state: Mutex::new(LinkState {
                ready: false,
                since: now,
                last_ack: now,
            }),
            stop: (Mutex::new(false), Condvar::new()),
            thread: Mutex::new(None),
        }
    }

    /// Starts and supervises the guard process. Never fails: without a guard
    /// [`Self::ready`] stays false and the providers refuse to take fans.
    pub fn start(state_dir: PathBuf, sources: &[Source]) -> Arc<Self> {
        let link = Arc::new(Self::new());
        let mut args = vec![GUARD_ARG.into(), state_dir.into_os_string()];
        for source in sources {
            args.push(match source {
                Source::Hwmon => "hwmon".into(),
                Source::Gpu => "gpu".into(),
            });
        }
        let worker = link.clone();
        match std::thread::Builder::new()
            .name("fan-guard-link".into())
            .spawn(move || worker.supervise(&args))
        {
            Ok(handle) => *lock(&link.thread) = Some(handle),
            Err(error) => tracing::error!(%error, "fan guard not started"),
        }
        link
    }

    /// A control loop made progress.
    pub fn beat(&self, source: Source) {
        self.beats[source as usize].fetch_add(1, Ordering::SeqCst);
    }

    /// The guard process is running and answering.
    pub fn ready(&self) -> bool {
        lock(&self.state).ready
    }

    /// No guard has answered for [`LOST_AFTER`].
    pub fn lost(&self) -> bool {
        let state = lock(&self.state);
        !state.ready && state.since.elapsed() >= LOST_AFTER
    }

    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while !self.ready() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    pub fn status(&self) -> &'static str {
        if self.ready() {
            "ready"
        } else if self.lost() {
            "lost"
        } else {
            "starting"
        }
    }

    /// Orderly end after every fan was released: closes the pipe and waits
    /// briefly, so an installer can replace the executable afterwards.
    pub fn shutdown(&self) {
        *lock(&self.stop.0) = true;
        self.stop.1.notify_all();
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }

    fn set_ready(&self, ready: bool) {
        let mut state = lock(&self.state);
        if state.ready != ready {
            state.ready = ready;
            state.since = Instant::now();
        }
    }

    /// Waits; `true` means stop was requested.
    fn pause(&self, duration: Duration) -> bool {
        let guard = lock(&self.stop.0);
        *self
            .stop
            .1
            .wait_timeout_while(guard, duration, |stop| !*stop)
            .unwrap_or_else(|e| e.into_inner())
            .0
    }

    fn supervise(self: Arc<Self>, args: &[std::ffi::OsString]) {
        loop {
            match spawn_guard(args) {
                Ok(child) => {
                    if self.attend(child) {
                        return;
                    }
                    tracing::error!("fan guard stopped answering; restarting it");
                }
                Err(error) => tracing::error!(%error, "fan guard not started"),
            }
            self.set_ready(false);
            if self.pause(RESPAWN_DELAY) {
                return;
            }
        }
    }

    /// Feeds one guard process until it fails (`false`) or stop (`true`).
    fn attend(self: &Arc<Self>, mut child: Child) -> bool {
        let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return false;
        };
        lock(&self.state).last_ack = Instant::now();
        // A late line of a replaced guard must not vouch for its successor.
        let current = Arc::new(AtomicBool::new(true));
        let (link, valid) = (self.clone(), current.clone());
        let reader = std::thread::Builder::new()
            .name("fan-guard-reader".into())
            .spawn(move || {
                for line in BufReader::new(output).lines() {
                    let Ok(line) = line else { return };
                    if !valid.load(Ordering::SeqCst) {
                        return;
                    }
                    lock(&link.state).last_ack = Instant::now();
                    match line.as_str() {
                        "ok" => {}
                        "ready" => link.set_ready(true),
                        event => tracing::warn!(event, "fan guard"),
                    }
                }
            });
        let mut failed = reader.is_err();
        let mut last_loop = Instant::now();
        let mut stopping = false;
        while !failed {
            stopping = self.pause(SEND_INTERVAL);
            if stopping {
                break;
            }
            let now = Instant::now();
            if now.duration_since(last_loop) > Duration::from_secs(1) {
                // This process was suspended, not the guard.
                lock(&self.state).last_ack = now;
            }
            last_loop = now;
            let line = format!(
                "{} {}\n",
                self.beats[0].load(Ordering::SeqCst),
                self.beats[1].load(Ordering::SeqCst)
            );
            failed = input.write_all(line.as_bytes()).is_err()
                || lock(&self.state).last_ack.elapsed() > ACK_TIMEOUT
                || !matches!(child.try_wait(), Ok(None));
        }
        current.store(false, Ordering::SeqCst);
        self.set_ready(false);
        if !stopping {
            let _ = child.kill();
        }
        drop(input);
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        stopping
    }

    #[cfg(test)]
    pub(crate) fn fake(ready: bool) -> Arc<Self> {
        let link = Self::new();
        lock(&link.state).ready = ready;
        Arc::new(link)
    }

    /// Test only: guard availability, `since` ago.
    #[cfg(test)]
    pub(crate) fn set_fake(&self, ready: bool, since: Duration) {
        let mut state = lock(&self.state);
        state.ready = ready;
        state.since = Instant::now().checked_sub(since).unwrap();
    }
}

fn spawn_guard(args: &[std::ffi::OsString]) -> std::io::Result<Child> {
    // On Linux the running image stays reachable even after an upgrade
    // replaced or removed the file.
    let executable = if cfg!(target_os = "linux") {
        PathBuf::from("/proc/self/exe")
    } else {
        std::env::current_exe()?
    };
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    // Own process group: Ctrl+C in the daemon's terminal must not reach it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.arg0("freergbd-fan-guard").process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    command.spawn()
}

// ----------------------------------------------------------------- guard side

struct Pulse {
    beats: [u64; 2],
    changed: [Instant; 2],
    closed: bool,
}

/// Runs the guard until the daemon is gone and every journaled fan has been
/// returned (or the retries are used up).
pub fn run(state_dir: &Path, sources: &[Source]) -> std::io::Result<()> {
    let _signals = ignore_termination()?;
    let now = Instant::now();
    let pulse = Arc::new(Mutex::new(Pulse {
        beats: [0; 2],
        changed: [now; 2],
        closed: false,
    }));
    // Output goes through one thread: a blocked reader must never stall the
    // guard loop.
    let (out, lines) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        for line in lines {
            let _ = writeln!(stdout, "{line}").and_then(|()| stdout.flush());
        }
    });
    let (shared, ack) = (pulse.clone(), out.clone());
    std::thread::Builder::new()
        .name("fan-guard-input".into())
        .spawn(move || {
            read_beats(std::io::stdin().lock(), &shared, &ack);
            lock(&shared).closed = true;
        })?;
    let _ = out.send("ready".into());

    let mut hwmon = sources
        .contains(&Source::Hwmon)
        .then(|| HwmonReturn::new(hwmon::journal_file(state_dir)));
    let mut gpu = sources
        .contains(&Source::Gpu)
        .then(|| GpuReturn::new(gpu_cooling::journal_file(state_dir)));
    let mut last_loop = Instant::now();
    let mut closed_at = None;
    let mut was_hung = [false; 2];
    loop {
        let now = Instant::now();
        let (closed, hung) = {
            let mut pulse = lock(&pulse);
            if now.duration_since(last_loop) > Duration::from_secs(1) {
                // The guard itself was suspended (system sleep): the missed
                // heartbeats say nothing about the daemon.
                pulse.changed = [now; 2];
            }
            let hung = pulse
                .changed
                .map(|at| now.saturating_duration_since(at) >= HANG_TIMEOUT);
            (pulse.closed, hung)
        };
        last_loop = now;
        if closed {
            closed_at.get_or_insert(now);
        }
        let mut done = true;
        for (source, returner) in [
            (Source::Hwmon, hwmon.as_mut().map(|r| r as &mut dyn Return)),
            (Source::Gpu, gpu.as_mut().map(|r| r as &mut dyn Return)),
        ] {
            let Some(returner) = returner else { continue };
            let active = closed || hung[source as usize];
            if active != was_hung[source as usize] {
                was_hung[source as usize] = active;
                returner.reset();
            }
            returner.refresh(closed);
            if !active {
                continue;
            }
            done &= returner.step(closed);
            if let Some(count) = returner.report() {
                let _ = out.send(format!("{source:?}: returned {count} fan(s)"));
            }
        }
        if let Some(at) = closed_at {
            if done || now.duration_since(at) >= RETRY_AFTER_EXIT {
                return if done {
                    Ok(())
                } else {
                    Err(std::io::Error::other("not every fan could be returned"))
                };
            }
            std::thread::sleep(Duration::from_millis(20));
        } else {
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}

fn read_beats(mut input: impl BufRead, pulse: &Mutex<Pulse>, ack: &mpsc::Sender<String>) {
    let mut line = String::new();
    loop {
        line.clear();
        match input.by_ref().take(64).read_line(&mut line) {
            Ok(n) if n > 0 && line.ends_with('\n') => {}
            _ => return,
        }
        let mut numbers = line.split_whitespace().map(str::parse::<u64>);
        let (Some(Ok(hwmon)), Some(Ok(gpu))) = (numbers.next(), numbers.next()) else {
            return;
        };
        let now = Instant::now();
        let mut pulse = lock(pulse);
        for (i, beat) in [hwmon, gpu].into_iter().enumerate() {
            if pulse.beats[i] != beat {
                pulse.beats[i] = beat;
                pulse.changed[i] = now;
            }
        }
        drop(pulse);
        let _ = ack.send("ok".into());
    }
}

/// Keeps handlers installed so a signal to the whole service (systemd stop,
/// terminal close) cannot end the guard before the daemon; only the closed
/// pipe does.
fn ignore_termination() -> std::io::Result<impl Sized> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let entered = runtime.enter();
    #[cfg(unix)]
    let signals = {
        use tokio::signal::unix::{signal, SignalKind};
        [
            signal(SignalKind::interrupt())?,
            signal(SignalKind::terminate())?,
            signal(SignalKind::hangup())?,
        ]
    };
    #[cfg(windows)]
    let signals = (
        tokio::signal::windows::ctrl_c()?,
        tokio::signal::windows::ctrl_break()?,
    );
    drop(entered);
    Ok((signals, runtime))
}

/// One fan backend as seen by the guard loop. No method may block on hardware.
trait Return {
    /// A new incident starts or the daemon recovered.
    fn reset(&mut self);
    /// Re-reads the journal.
    fn refresh(&mut self, closed: bool);
    /// Works towards returning every fan; `true` once all are returned.
    fn step(&mut self, closed: bool) -> bool;
    /// Number of returned fans, once per incident.
    fn report(&mut self) -> Option<usize>;
}

/// Journal content plus the last good copy for a momentarily unreadable file.
struct Watched<T> {
    path: PathBuf,
    bytes: Vec<u8>,
    entries: Vec<T>,
    frozen: bool,
}

impl<T: serde::de::DeserializeOwned> Watched<T> {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            bytes: Vec::new(),
            entries: Vec::new(),
            frozen: false,
        }
    }

    fn refresh(&mut self, closed: bool, parse: impl Fn(&[u8]) -> Option<Vec<T>>) {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return,
        };
        if closed && self.frozen && bytes != self.bytes {
            // A new daemon has taken over the journal and its fans.
            self.entries.clear();
            self.bytes = bytes;
            return;
        }
        self.frozen |= closed;
        if bytes == self.bytes {
            return;
        }
        if bytes.is_empty() {
            self.entries.clear();
        } else if let Some(entries) = parse(&bytes) {
            self.entries = entries;
        } else {
            return;
        }
        self.bytes = bytes;
    }
}

#[derive(Default)]
struct Job {
    busy: AtomicBool,
    returned: AtomicBool,
    attempted: AtomicBool,
}

/// Returns each header on its own thread, so one blocked driver cannot delay
/// the others.
struct HwmonReturn {
    journal: Watched<Original>,
    jobs: BTreeMap<PathBuf, Arc<Job>>,
    reported: bool,
}

impl HwmonReturn {
    fn new(path: PathBuf) -> Self {
        Self {
            journal: Watched::new(path),
            jobs: BTreeMap::new(),
            reported: false,
        }
    }
}

impl Return for HwmonReturn {
    fn reset(&mut self) {
        self.reported = false;
        // A still blocked attempt keeps its own job and thread.
        self.jobs.retain(|_, job| job.busy.load(Ordering::SeqCst));
    }

    fn refresh(&mut self, closed: bool) {
        self.journal.refresh(closed, hwmon::parse_journal);
    }

    fn step(&mut self, closed: bool) -> bool {
        let mut done = true;
        for original in &self.journal.entries {
            let job = self.jobs.entry(original.pwm_path.clone()).or_default();
            let returned = job.returned.load(Ordering::SeqCst);
            done &= returned;
            // While the daemon only hangs, a late write of it can undo the
            // return, so finished headers are checked again.
            if (closed && returned) || job.busy.swap(true, Ordering::SeqCst) {
                continue;
            }
            let (job, original) = (job.clone(), original.clone());
            let worker = job.clone();
            if std::thread::Builder::new()
                .name("fan-guard-hwmon".into())
                .spawn(move || {
                    let first = !worker.attempted.swap(true, Ordering::SeqCst);
                    let ok = hwmon::emergency_return(&original, first).is_ok();
                    worker.returned.store(ok, Ordering::SeqCst);
                    worker.busy.store(false, Ordering::SeqCst);
                })
                .is_err()
            {
                job.busy.store(false, Ordering::SeqCst);
            }
        }
        done
    }

    fn report(&mut self) -> Option<usize> {
        let entries = &self.journal.entries;
        let all = !entries.is_empty()
            && entries.iter().all(|o| {
                self.jobs
                    .get(&o.pwm_path)
                    .is_some_and(|j| j.returned.load(Ordering::SeqCst))
            });
        (all && !std::mem::replace(&mut self.reported, true)).then_some(entries.len())
    }
}

/// GPU returns run on one worker that owns the vendor libraries. They are
/// loaded as soon as a fan is journaled, not only in the emergency.
struct GpuReturn {
    journal: Watched<String>,
    worker: Option<mpsc::Sender<Vec<String>>>,
    returned: Arc<Mutex<BTreeSet<String>>>,
    busy: Arc<AtomicBool>,
    requested: Option<Instant>,
    reported: bool,
}

impl GpuReturn {
    fn new(path: PathBuf) -> Self {
        Self {
            journal: Watched::new(path),
            worker: None,
            returned: Default::default(),
            busy: Default::default(),
            requested: None,
            reported: false,
        }
    }

    fn all_returned(&self) -> bool {
        let returned = lock(&self.returned);
        self.journal.entries.iter().all(|id| returned.contains(id))
    }
}

fn gpu_worker(
    requests: mpsc::Receiver<Vec<String>>,
    returned: Arc<Mutex<BTreeSet<String>>>,
    busy: Arc<AtomicBool>,
) {
    let mut backends = gpu_cooling::GpuCooling::platform_backends();
    let discover = |backends: &mut Vec<Box<dyn GpuBackend>>| -> BTreeMap<String, usize> {
        backends
            .iter_mut()
            .enumerate()
            .flat_map(|(i, b)| b.discover().into_iter().map(move |f| (f.id, i)))
            .collect()
    };
    let mut known = discover(&mut backends);
    for fans in requests {
        if fans.iter().any(|id| !known.contains_key(id)) {
            known = discover(&mut backends);
        }
        for id in fans {
            let ok = known
                .get(&id)
                .is_some_and(|&backend| backends[backend].release(&id).is_ok());
            if ok {
                lock(&returned).insert(id);
            } else {
                lock(&returned).remove(&id);
            }
        }
        busy.store(false, Ordering::SeqCst);
    }
}

impl Return for GpuReturn {
    fn reset(&mut self) {
        self.reported = false;
        self.requested = None;
        lock(&self.returned).clear();
    }

    fn refresh(&mut self, closed: bool) {
        self.journal.refresh(closed, gpu_cooling::parse_journal);
        if self.worker.is_none() && !self.journal.entries.is_empty() {
            let (tx, rx) = mpsc::channel();
            let (returned, busy) = (self.returned.clone(), self.busy.clone());
            if std::thread::Builder::new()
                .name("fan-guard-gpu".into())
                .spawn(move || gpu_worker(rx, returned, busy))
                .is_ok()
            {
                self.worker = Some(tx);
            }
        }
    }

    fn step(&mut self, closed: bool) -> bool {
        let done = self.all_returned();
        // A successful return cannot be read back; repeat it while the hung
        // daemon could still complete an old write. Failures retry sooner.
        let wait = if done {
            GPU_REPEAT
        } else {
            Duration::from_millis(500)
        };
        let due = self.requested.is_none_or(|at| at.elapsed() >= wait);
        if (closed && done) || !due || self.journal.entries.is_empty() {
            return done;
        }
        if let Some(worker) = &self.worker {
            if !self.busy.swap(true, Ordering::SeqCst) {
                self.requested = Some(Instant::now());
                if worker.send(self.journal.entries.clone()).is_err() {
                    // The worker died with a driver fault: start another one.
                    self.busy.store(false, Ordering::SeqCst);
                    self.worker = None;
                }
            }
        }
        done
    }

    fn report(&mut self) -> Option<usize> {
        let ready = !self.journal.entries.is_empty() && self.all_returned();
        (ready && !std::mem::replace(&mut self.reported, true))
            .then_some(self.journal.entries.len())
    }
}

/// Guard entry point for `main`; `args` follow [`GUARD_ARG`].
pub fn serve(args: impl IntoIterator<Item = std::ffi::OsString>) -> std::io::Result<()> {
    let mut args = args.into_iter();
    let state_dir = PathBuf::from(
        args.next()
            .ok_or_else(|| std::io::Error::other("missing state directory"))?,
    );
    let mut sources = Vec::new();
    for arg in args {
        sources.push(match arg.to_str() {
            Some("hwmon") => Source::Hwmon,
            Some("gpu") => Source::Gpu,
            _ => return Err(std::io::Error::other("unknown fan source")),
        });
    }
    run(&state_dir, &sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_leaves_room_below_five_seconds() {
        let worst = LOOP_PERIOD + HANG_TIMEOUT + SEND_INTERVAL + POLL_INTERVAL;
        assert!(worst < Duration::from_millis(4500));
        assert!(RETAKE_GAP + SEND_INTERVAL < HANG_TIMEOUT);
    }

    #[test]
    fn repeated_or_malformed_beats_do_not_count_as_progress() {
        let old = Instant::now().checked_sub(HANG_TIMEOUT).unwrap();
        let pulse = Mutex::new(Pulse {
            beats: [7, 7],
            changed: [old; 2],
            closed: false,
        });
        let (tx, rx) = mpsc::channel();
        read_beats(&b"7 8\nnonsense\n9 9\n"[..], &pulse, &tx);
        let pulse = lock(&pulse);
        assert_eq!(pulse.beats, [7, 8], "input ends at the malformed line");
        assert_eq!(pulse.changed[0], old);
        assert!(pulse.changed[1] > old);
        assert_eq!(rx.try_iter().count(), 1);
    }

    #[test]
    fn a_journal_rewritten_by_a_new_daemon_is_left_alone() {
        let path =
            std::env::temp_dir().join(format!("freergb-guard-journal-{}", std::process::id()));
        std::fs::write(&path, br#"{"version":1,"fans":["a"]}"#).unwrap();
        let mut watched = Watched::new(path.clone());
        watched.refresh(true, gpu_cooling::parse_journal);
        assert_eq!(watched.entries, ["a"]);
        std::fs::write(&path, br#"{"version":1,"fans":["a","b"]}"#).unwrap();
        watched.refresh(true, gpu_cooling::parse_journal);
        assert!(watched.entries.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
