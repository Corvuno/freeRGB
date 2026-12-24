//! A copy that runs from its own folder instead of being installed. Nothing
//! keeps its service alive, so the window starts it and stops it again.
//!
//! Such a folder has `freeRGB.exe`, which prepares and starts everything, and
//! this program in `app`.

use crate::ctx::Ctx;
use serde_json::json;
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Passed by `freeRGB.exe`: the service runs already.
const STARTED: &str = "--started";
/// The service gives the lights and fans back before it ends.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// `freeRGB.exe` of the folder that `program` belongs to.
fn starter_of(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?.parent()?;
    let starter = folder.join("freeRGB.exe");
    (folder.join("start.ps1").is_file() && starter.is_file()).then_some(starter)
}

fn starter() -> Option<PathBuf> {
    starter_of(&std::env::current_exe().ok()?)
}

/// Opened without the service, for example from a pinned icon: the starter
/// takes over and opens the window again.
pub fn handed_over() -> bool {
    if std::env::args_os().any(|arg| arg == STARTED) {
        return false;
    }
    starter().is_some_and(|starter| Command::new(starter).spawn().is_ok())
}

/// Closing the window waits for the last changes, stops the service of this
/// folder with all of its helpers and ends this program. The event loop is not
/// asked, because it may go on without a window.
pub fn stop_on_close(ctx: &Ctx) {
    if starter().is_none() {
        return;
    }
    let ctx = ctx.clone();
    ctx.ui().window().on_close_requested(move || {
        let last = ctx.last_call();
        std::thread::spawn(move || {
            let _ = last.recv_timeout(Duration::from_secs(3));
            stop();
            crate::startup::closed();
            std::process::exit(0);
        });
        slint::CloseRequestResponse::HideWindow
    });
}

fn stop() {
    let Ok(service) = std::env::current_exe()
        .map(|gui| gui.with_file_name(format!("freergbd{}", std::env::consts::EXE_SUFFIX)))
    else {
        return;
    };
    let since = Instant::now();
    // `false` is a service from another folder, an error means that it is gone.
    while matches!(
        freergb_client::call("daemon.shutdown_if", json!({ "expected_executable": service })),
        Ok(answer) if answer == true
    ) && since.elapsed() < STOP_WAIT
    {
        std::thread::sleep(Duration::from_millis(150));
    }
    // The icon of an installed copy has nothing left to show.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "freergb-tray.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_with_the_starter_is_portable() {
        let root = std::env::temp_dir().join(format!("freergb-portable-{}", std::process::id()));
        let program = root.join("app").join("freergb-gui.exe");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("freeRGB.exe"), "").unwrap();
        assert_eq!(starter_of(&program), None);
        std::fs::write(root.join("start.ps1"), "").unwrap();
        assert_eq!(starter_of(&program), Some(root.join("freeRGB.exe")));
        assert_eq!(starter_of(&root.join("freeRGB.exe")), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
