//! The parts of the desktop session the background service needs: which
//! application is in the foreground, global shortcuts, and the programs to
//! choose from. Supported on Windows and Linux/X11; on Wayland only KDE Plasma
//! names the active window. Wayland offers neither to ordinary clients.
//! Nothing else is kept: no titles, no full paths, no key strokes.

mod programs;
pub use programs::{list as programs, Program};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "linux")]
mod kwin;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
use x11 as platform;

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::Key;
    const REASON: &str = "This operating system is not supported";
    pub fn support() -> Result<(), String> {
        Err(REASON.into())
    }
    pub fn shortcut_support() -> Result<(), String> {
        support()
    }
    pub fn foreground() -> Option<String> {
        None
    }
    pub fn rest(_: bool) {}
    pub fn windows() -> Vec<String> {
        Vec::new()
    }
    pub struct Registration;
    impl Registration {
        pub fn new(_: &[Key]) -> Result<Self, String> {
            Err(REASON.into())
        }
        pub fn pressed(&mut self) -> Vec<usize> {
            Vec::new()
        }
    }
}

/// Identifies the current boot: a UUID on Linux, the boot time in Unix seconds
/// on Windows (it can move by a few seconds when the clock is corrected).
pub fn boot_identity() -> Option<String> {
    #[cfg(target_os = "linux")]
    return std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|id| id.trim().to_owned());
    #[cfg(windows)]
    return std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .checked_sub(platform::uptime())
        .map(|boot| boot.as_secs().to_string());
    #[cfg(not(any(windows, target_os = "linux")))]
    None
}

/// Gives back the memory only the start of this process needed. Windows keeps
/// such pages in the process until memory runs short; what is used again comes
/// back by itself, so call it once and not regularly. Linux needs nothing.
pub fn release_startup_memory() {
    #[cfg(windows)]
    platform::release_startup_memory();
}

/// Ctrl plus the given modifiers plus F1–F12.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub alt: bool,
    pub shift: bool,
    pub function: u8,
}

/// `Err` explains why this session offers no global shortcuts.
pub fn shortcut_support() -> Result<(), String> {
    platform::shortcut_support()
}

/// Frees what `foreground` and `programs` keep between calls: once they were not
/// used for some seconds, or `now`, which has to happen before the process ends.
pub fn rest(now: bool) {
    platform::rest(now);
}

/// `Err` explains why this session offers no foreground detection.
pub fn support() -> Result<(), String> {
    platform::support()
}

/// Executable file name (no path) of the focused application.
pub fn foreground() -> Option<String> {
    platform::foreground()
}

/// Registered global shortcuts; dropping releases them.
pub struct Registration(platform::Registration);

impl Registration {
    /// All keys are registered or none.
    pub fn new(keys: &[Key]) -> Result<Self, String> {
        if keys.iter().any(|key| !(1..=12).contains(&key.function)) {
            return Err("invalid function key".into());
        }
        platform::Registration::new(keys).map(Self)
    }
    /// Indexes into `keys` pressed since the last call. Never blocks.
    pub fn pressed(&mut self) -> Vec<usize> {
        self.0.pressed()
    }
}
