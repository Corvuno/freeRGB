//! The parts of the desktop session the background service needs: which
//! application is in the foreground, and global shortcuts. Supported on
//! Windows and Linux/X11. Wayland offers neither to ordinary clients.
//! Nothing else is read: no titles, no full paths, no key strokes.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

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
    pub fn foreground() -> Option<String> {
        None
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

/// Ctrl plus the given modifiers plus F1–F12.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub alt: bool,
    pub shift: bool,
    pub function: u8,
}

/// `Err` explains why this session offers no foreground detection or shortcuts.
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
