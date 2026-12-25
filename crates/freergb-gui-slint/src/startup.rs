//! Gets a window on screen on every PC. On Windows the processor draws it: that
//! costs little and saves the graphics driver's memory, most of what the window
//! needed (docs/PERFORMANCE.md). Elsewhere the graphics card draws, or the
//! processor if that fails. If nothing works, a message offers the previous GUI.

use crate::i18n::tf;
use crate::prefs::config_root;
use crate::service::sibling;
use freergb_client::startlog;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

/// Set by the user to draw without the graphics card, or with it (`0`); set to
/// `RETRY` by ourselves.
const SOFTWARE: &str = "FREERGB_SOFTWARE_RENDERER";
const RETRY: &str = "retry";
const PROGRAM: &str = "freergb-gui";
const LEGACY: &str = "freergb-gui-legacy";
/// A driver that crashes takes the process with it; then this file is left.
const MARKER: &str = "gui-start";
/// Kept while the graphics card is not used, until the next version.
const NO_GPU: &str = concat!("software ", env!("CARGO_PKG_VERSION"));

/// A window that lives this long has started.
const STARTED_AFTER: Duration = Duration::from_secs(2);

fn marker() -> Option<PathBuf> {
    config_root().map(|root| root.join(MARKER))
}

fn mark(text: &str) {
    if let Some(path) = marker() {
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, text);
    }
}

/// Whether the last start left a reason not to use the graphics card. A start
/// that is only `age` old may be another window that is still opening.
fn failed_before(marker: Option<&str>, age: Duration) -> bool {
    match marker {
        Some("starting") => age > 2 * STARTED_AFTER,
        text => text == Some(NO_GPU),
    }
}

/// Whether the processor draws: what the user set, else the system's default.
fn use_software(set: Option<&str>, failed: bool) -> bool {
    match set {
        Some(value) => value != "0",
        None => cfg!(windows) || failed,
    }
}

fn last_start() -> (Option<String>, Duration) {
    let Some(path) = marker() else {
        return (None, Duration::ZERO);
    };
    let age = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.elapsed().ok())
        .unwrap_or_default();
    (std::fs::read_to_string(path).ok(), age)
}

/// What a window that opened proves for the next start.
fn started(software: bool) {
    if !software {
        if let Some(path) = marker() {
            let _ = std::fs::remove_file(path);
        }
    } else if !cfg!(windows) && std::env::var_os(SOFTWARE).is_none_or(|value| value == RETRY) {
        mark(NO_GPU);
    }
}

/// A window that was closed right away had opened, too.
pub fn closed() {
    if last_start().0.as_deref() == Some("starting") {
        started(false);
    }
}

fn note(text: &str) {
    eprintln!("{text}");
    startlog::note(PROGRAM, text);
}

fn open_legacy() -> bool {
    let Some(path) = sibling(LEGACY) else {
        return false;
    };
    crate::service::start_for_legacy();
    Command::new(path).spawn().is_ok()
}

/// Runs the GUI; `open` creates the window, passes its argument to [`watch`] and
/// returns when the window is closed.
pub fn run(open: impl FnOnce(bool) -> Result<(), slint::PlatformError>) -> ExitCode {
    startlog::begin(PROGRAM, env!("CARGO_PKG_VERSION"));
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--legacy") {
        if open_legacy() {
            return ExitCode::SUCCESS;
        }
        note(&format!("{LEGACY} is not installed next to this program"));
        return ExitCode::FAILURE;
    }
    let (before, age) = last_start();
    let set = std::env::var_os(SOFTWARE);
    let software = use_software(
        set.as_ref().map(|value| value.to_str().unwrap_or_default()),
        failed_before(before.as_deref(), age),
    );
    if software && !cfg!(windows) {
        startlog::note(PROGRAM, "drawing without the graphics card");
    }
    let result = if software {
        slint::BackendSelector::new()
            .renderer_name("software".into())
            .select()
    } else {
        mark("starting");
        Ok(())
    }
    .and_then(|()| open(software));
    let Err(error) = result else {
        started(software);
        return ExitCode::SUCCESS;
    };
    note(&format!("cannot open the window: {error}"));
    if !software {
        if let Some(path) = marker() {
            let _ = std::fs::remove_file(path);
        }
        let again = std::env::current_exe()
            .and_then(|exe| Command::new(exe).args(&args).env(SOFTWARE, RETRY).spawn());
        if again.is_ok() {
            return ExitCode::SUCCESS;
        }
    }
    let text = tf("startup.failed", &[("error", &error.to_string())]);
    if ask(&text) && open_legacy() {
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}

/// Call before the event loop runs.
pub fn watch(software: bool) {
    slint::Timer::single_shot(STARTED_AFTER, move || {
        startlog::note(PROGRAM, "window is open");
        started(software);
    });
}

/// Yes/no question outside of our own window, which cannot be shown.
fn ask(text: &str) -> bool {
    let yes = |command: &mut Command| command.status().ok().map(|status| status.success());
    if cfg!(windows) {
        let mut command = Command::new("powershell");
        command
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command"])
            .arg(
                "Add-Type -AssemblyName System.Windows.Forms; \
                 if ([System.Windows.Forms.MessageBox]::Show($env:FREERGB_TEXT, 'freeRGB', 'YesNo', 'Warning') \
                 -eq 'Yes') { exit 0 } else { exit 1 }",
            )
            .env("FREERGB_TEXT", text);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        return yes(&mut command).unwrap_or(false);
    }
    yes(Command::new("zenity")
        .args(["--question", "--no-markup", "--title=freeRGB"])
        .arg(format!("--text={text}")))
    .or_else(|| yes(Command::new("kdialog").args(["--title", "freeRGB", "--yesno", text])))
    .or_else(|| yes(Command::new("xmessage").args(["-buttons", "OK:0,Cancel:1", text])))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crashed_start_avoids_the_graphics_card_until_the_next_version() {
        let (now, later) = (Duration::ZERO, Duration::from_secs(60));
        assert!(!failed_before(None, later));
        assert!(failed_before(Some("starting"), later));
        assert!(!failed_before(Some("starting"), now), "a second window");
        assert!(failed_before(Some(NO_GPU), now));
        assert!(!failed_before(Some("software 0.0.0-old"), later));
    }

    #[test]
    fn the_user_chooses_who_draws_the_window() {
        assert!(!use_software(Some("0"), true));
        assert!(use_software(Some("1"), false));
        assert!(use_software(Some(RETRY), false));
        assert!(use_software(None, true));
        assert_eq!(use_software(None, false), cfg!(windows));
    }
}
