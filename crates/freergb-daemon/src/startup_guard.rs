//! Stops freeRGB from freezing a computer on every start.
//!
//! The daemon starts with the session, so anything that hangs the machine right
//! after it touches hardware would lock the user out. A marker on disk covers
//! the first minutes. If the computer went down inside that time on two starts
//! in a row, the daemon starts without any hardware access and says so until
//! the user allows it again.
//!
//! Only starts with a reboot in between count. A daemon that merely crashed
//! must reopen its hardware, because it may still have fans to return.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A start that gets this far did not freeze the computer.
pub const PROVEN: Duration = Duration::from_secs(180);
const LIMIT: u32 = 2;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Marker {
    /// Boot in which the current attempt runs; `None` once it is over.
    pending: Option<String>,
    /// Attempts in a row during which the computer went down.
    frozen: u32,
}

#[derive(Default)]
pub struct StartupGuard {
    path: Option<PathBuf>,
    marker: Marker,
}

impl StartupGuard {
    /// Records an attempt in `directory` before any hardware is opened.
    /// Check [`held`](Self::held) afterwards.
    pub fn begin(directory: &Path, boot: &str) -> Self {
        let path = directory.join("startup-guard.json");
        let mut marker = match std::fs::read(&path) {
            // The write is atomic, so damage means the machine went down badly.
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(Marker {
                pending: None,
                frozen: LIMIT,
            }),
            Err(_) => Marker::default(),
        };
        if let Some(previous) = marker.pending.take() {
            if !same_boot(&previous, boot) {
                marker.frozen += 1;
            }
        }
        if marker.frozen < LIMIT {
            marker.pending = Some(boot.to_owned());
        }
        let guard = Self {
            path: Some(path),
            marker,
        };
        guard.save();
        guard
    }

    /// The hardware must stay closed.
    pub fn held(&self) -> bool {
        self.marker.frozen >= LIMIT
    }

    /// The start is over: it lasted long enough or ended in an orderly way.
    pub fn finish(&mut self) {
        if !self.held() && self.marker.pending.is_some() {
            self.marker = Marker::default();
            self.save();
        }
    }

    /// The user wants hardware access again, from the next start on.
    pub fn allow(&mut self) {
        self.marker = Marker::default();
        self.save();
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let result = serde_json::to_vec(&self.marker)
            .map_err(std::io::Error::other)
            .and_then(|bytes| crate::gpu_cooling::durable_write(path, &bytes));
        if let Err(error) = result {
            tracing::error!(%error, "startup guard not saved");
        }
    }
}

/// Windows only offers the boot time, which moves slightly with the clock.
fn same_boot(a: &str, b: &str) -> bool {
    match (a.parse::<i64>(), b.parse::<i64>()) {
        (Ok(a), Ok(b)) => (a - b).abs() <= 10,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "freergb-startup-guard-{tag}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn two_frozen_starts_close_the_hardware_until_the_user_allows_it() {
        let dir = Dir::new("frozen");
        assert!(!StartupGuard::begin(&dir.0, "boot-1").held());
        assert!(!StartupGuard::begin(&dir.0, "boot-2").held());
        assert!(StartupGuard::begin(&dir.0, "boot-3").held());
        // Running fine without hardware proves nothing about the hardware.
        let mut held = StartupGuard::begin(&dir.0, "boot-4");
        held.finish();
        assert!(held.held());
        assert!(StartupGuard::begin(&dir.0, "boot-5").held());
        held.allow();
        assert!(!held.held());
        assert!(!StartupGuard::begin(&dir.0, "boot-6").held());
    }

    #[test]
    fn a_finished_start_clears_an_earlier_freeze() {
        let dir = Dir::new("finished");
        StartupGuard::begin(&dir.0, "boot-1");
        StartupGuard::begin(&dir.0, "boot-2").finish();
        StartupGuard::begin(&dir.0, "boot-3");
        assert!(!StartupGuard::begin(&dir.0, "boot-4").held());
    }

    #[test]
    fn daemon_crashes_without_a_reboot_never_close_the_hardware() {
        let dir = Dir::new("crash");
        for _ in 0..5 {
            assert!(!StartupGuard::begin(&dir.0, "1766430000").held());
            assert!(!StartupGuard::begin(&dir.0, "1766430004").held());
        }
        assert!(!same_boot("1766430000", "1766430060"));
    }

    #[test]
    fn a_damaged_marker_closes_the_hardware() {
        let dir = Dir::new("damaged");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("startup-guard.json"), [0; 40]).unwrap();
        assert!(StartupGuard::begin(&dir.0, "boot-1").held());
    }
}
