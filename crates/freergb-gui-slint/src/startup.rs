//! Gets a window on screen on every PC: normally drawn by the graphics card,
//! otherwise by the processor, and if both fail with a message that offers the
//! previous GUI.

use crate::i18n::tf;
use crate::prefs::config_root;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

/// Set by the user to draw without the graphics card, or to `RETRY` by ourselves.
const SOFTWARE: &str = "FREERGB_SOFTWARE_RENDERER";
const RETRY: &str = "retry";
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
    } else if std::env::var_os(SOFTWARE).is_none_or(|value| value == RETRY) {
        mark(NO_GPU);
    }
}

/// A window that was closed right away had opened, too.
pub fn closed() {
    if last_start().0.as_deref() == Some("starting") {
        started(false);
    }
}

fn sibling(name: &str) -> Option<PathBuf> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

fn open_legacy() -> bool {
    sibling(LEGACY).is_some_and(|path| Command::new(path).spawn().is_ok())
}

/// Runs the GUI; `open` creates the window, passes its argument to [`watch`] and
/// returns when the window is closed.
pub fn run(open: impl FnOnce(bool) -> Result<(), slint::PlatformError>) -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--legacy") {
        if open_legacy() {
            return ExitCode::SUCCESS;
        }
        eprintln!("{LEGACY} is not installed next to this program");
        return ExitCode::FAILURE;
    }
    let (before, age) = last_start();
    let software = std::env::var_os(SOFTWARE).is_some() || failed_before(before.as_deref(), age);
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
    eprintln!("cannot open the window: {error}");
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
    slint::Timer::single_shot(STARTED_AFTER, move || started(software));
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
}
