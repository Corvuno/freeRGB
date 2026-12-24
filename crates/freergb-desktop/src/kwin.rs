//! KDE Plasma on Wayland. Wayland itself tells no program which window has the
//! focus, but KWin runs small scripts on request, and its documented scripting
//! interface knows the windows. The script sends back process ids, nothing else.
//!
//! <https://develop.kde.org/docs/plasma/kwin/api/>

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use zbus::blocking::{connection, Connection};

const NAME: &str = "freergb-windows";
const PATH: &str = "/org/freergb/Windows";
const TIMEOUT: Duration = Duration::from_secs(2);
/// How long a failure is taken as the answer.
const RETRY: Duration = Duration::from_secs(30);
/// KWin forgets its scripts when it restarts.
const CHECK: Duration = Duration::from_secs(10);
/// The script goes this long after the last question.
const IDLE: Duration = Duration::from_secs(5);

/// Works in Plasma 5 and 6, which name the same things differently. Numbers go
/// as text, because `callDBus` picks their type itself.
const SCRIPT: &str = r#"(function () {
    const six = workspace.windowActivated !== undefined;
    function report() {
        const active = six ? workspace.activeWindow : workspace.activeClient;
        const all = six ? workspace.windowList() : workspace.clientList();
        const open = all.filter(w => w && w.normalWindow).map(w => String(w.pid));
        callDBus("@BUS@", "@PATH@", "org.freergb.Windows", "Report",
                 active ? String(active.pid) : "", open.join(","));
    }
    (six ? workspace.windowActivated : workspace.clientActivated).connect(report);
    (six ? workspace.windowAdded : workspace.clientAdded).connect(report);
    (six ? workspace.windowRemoved : workspace.clientRemoved).connect(report);
    report();
})();
"#;

#[derive(Clone, Default, Debug, PartialEq)]
struct Report {
    active: Option<u32>,
    open: Vec<u32>,
}

impl Report {
    fn parse(active: &str, open: &str) -> Self {
        // Windows without a known process have the id 0 or -1.
        let id = |text: &str| text.parse().ok().filter(|id| *id != 0);
        Self {
            active: id(active),
            open: open.split(',').filter_map(id).take(1024).collect(),
        }
    }
}

type Shared = Arc<(Mutex<Option<Report>>, Condvar)>;

struct Receiver(Shared);

#[zbus::interface(name = "org.freergb.Windows")]
impl Receiver {
    fn report(&self, active: &str, open: &str) {
        *lock(&self.0 .0) = Some(Report::parse(active, open));
        self.0 .1.notify_all();
    }
}

/// The script in KWin; dropping removes it.
struct Watcher {
    bus: Connection,
    file: PathBuf,
    latest: Shared,
    checked: Instant,
}

impl Watcher {
    fn new() -> Result<Self, String> {
        let text = |e: zbus::Error| e.to_string();
        let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
        let latest = Shared::default();
        let bus = connection::Builder::session()
            .and_then(|b| b.serve_at(PATH, Receiver(latest.clone())))
            .and_then(|b| b.method_timeout(TIMEOUT).build())
            .map_err(text)?;
        let name = bus.unique_name().ok_or("no name on the session bus")?;
        let script = SCRIPT.replace("@BUS@", name).replace("@PATH@", PATH);
        let watcher = Self {
            file: PathBuf::from(folder).join(format!("{NAME}.js")),
            bus,
            latest,
            checked: Instant::now(),
        };
        std::fs::write(&watcher.file, script).map_err(|e| e.to_string())?;
        watcher.load().map_err(text)?;
        let (report, arrived) = &*watcher.latest;
        let (first, _) = arrived
            .wait_timeout_while(lock(report), TIMEOUT, |r| r.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        if first.is_none() {
            return Err("the script did not answer".into());
        }
        drop(first);
        Ok(watcher)
    }

    fn call<A>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: &A,
    ) -> zbus::Result<zbus::Message>
    where
        A: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.bus
            .call_method(Some("org.kde.KWin"), path, Some(interface), method, args)
    }

    fn scripting<A>(&self, method: &str, args: &A) -> zbus::Result<zbus::Message>
    where
        A: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.call("/Scripting", "org.kde.kwin.Scripting", method, args)
    }

    fn load(&self) -> zbus::Result<()> {
        // One may be left from a service that was killed.
        self.scripting("unloadScript", &NAME)?;
        let file = self.file.to_string_lossy();
        let id: i32 = self
            .scripting("loadScript", &(&*file, NAME))?
            .body()
            .deserialize()?;
        let run = |path: String| self.call(&path, "org.kde.kwin.Script", "run", &());
        // Plasma 6, then Plasma 5.
        run(format!("/Scripting/Script{id}")).or_else(|_| run(format!("/{id}")))?;
        Ok(())
    }

    fn loaded(&self) -> bool {
        self.scripting("isScriptLoaded", &NAME)
            .and_then(|reply| reply.body().deserialize::<bool>())
            .unwrap_or(false)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.scripting("unloadScript", &NAME);
        let _ = std::fs::remove_file(&self.file);
    }
}

#[derive(Default)]
struct State {
    watcher: Option<Watcher>,
    used: Option<Instant>,
    failed: Option<(Instant, String)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    watcher: None,
    used: None,
    failed: None,
});

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn latest() -> Result<Report, String> {
    let mut state = lock(&STATE);
    let now = Instant::now();
    if let Some((at, reason)) = &state.failed {
        if now.duration_since(*at) < RETRY {
            return Err(reason.clone());
        }
        state.failed = None;
    }
    if let Some(watcher) = &mut state.watcher {
        if now.duration_since(watcher.checked) >= CHECK {
            watcher.checked = now;
            if !watcher.loaded() {
                state.watcher = None;
            }
        }
    }
    if state.watcher.is_none() {
        match Watcher::new() {
            Ok(watcher) => state.watcher = Some(watcher),
            Err(e) => {
                let reason = format!("KDE did not name the active window: {e}");
                state.failed = Some((now, reason.clone()));
                return Err(reason);
            }
        }
    }
    state.used = Some(now);
    let report = state
        .watcher
        .as_ref()
        .and_then(|w| lock(&w.latest.0).clone());
    Ok(report.unwrap_or_default())
}

pub fn active() -> Option<u32> {
    latest().ok()?.active
}

pub fn open() -> Vec<u32> {
    latest().map(|r| r.open).unwrap_or_default()
}

/// Why KWin did not answer last time.
pub fn problem() -> Result<(), String> {
    match &lock(&STATE).failed {
        Some((at, reason)) if at.elapsed() < RETRY => Err(reason.clone()),
        _ => Ok(()),
    }
}

/// Removes the script once nobody has asked for a while, or at once.
pub fn rest(now: bool) {
    let mut state = lock(&STATE);
    if now || state.used.is_none_or(|used| used.elapsed() > IDLE) {
        state.watcher = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_keep_only_real_processes() {
        assert_eq!(
            Report::parse("42", "7,,x,-1,0,42"),
            Report {
                active: Some(42),
                open: vec![7, 42],
            }
        );
        assert_eq!(Report::parse("", ""), Report::default());
        assert_eq!(Report::parse("undefined", "").active, None);
    }

    /// Needs a running KWin, see docs/TESTING.md.
    #[test]
    #[ignore = "needs KWin on the session bus"]
    fn kwin_names_the_open_windows() {
        let report = latest().unwrap();
        println!("{report:?}");
        assert!(!report.open.is_empty());
        assert!(report.active.is_some());
        rest(true);
        assert!(lock(&STATE).watcher.is_none());
    }
}
