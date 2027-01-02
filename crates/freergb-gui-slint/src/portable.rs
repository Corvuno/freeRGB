//! A copy that runs from its own folder, see [`freergb_client::portable`]. The
//! tray icon keeps its lights within reach after the window is closed; a folder
//! without that icon stops its service with the window.

use crate::ctx::Ctx;
use freergb_client::portable;
use serde_json::json;
use slint::ComponentHandle;
use std::process::Command;
use std::time::{Duration, Instant};

/// Passed by `freeRGB.exe`: the service runs already.
const STARTED: &str = "--started";
/// The service gives the lights and fans back before it ends.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// Opened without the service, for example from a pinned icon: the starter
/// takes over and opens the window again.
pub fn handed_over() -> bool {
    if std::env::args_os().any(|arg| arg == STARTED) {
        return false;
    }
    portable::folder().is_some_and(|f| Command::new(f.join("freeRGB.exe")).spawn().is_ok())
}

/// Closing the window waits for the last changes and ends this program. The
/// lights stay on if the tray icon is there to reach them; otherwise the service
/// of this folder stops with all of its helpers. The event loop is not asked,
/// because it may go on without a window.
pub fn on_close(ctx: &Ctx) {
    if portable::folder().is_none() {
        return;
    }
    let ctx = ctx.clone();
    ctx.ui().window().on_close_requested(move || {
        let last = ctx.last_call();
        std::thread::spawn(move || {
            let _ = last.recv_timeout(Duration::from_secs(3));
            if !show_tray_icon() {
                stop();
            }
            crate::startup::closed();
            std::process::exit(0);
        });
        slint::CloseRequestResponse::HideWindow
    });
}

/// A second icon ends by itself.
fn show_tray_icon() -> bool {
    crate::service::sibling("freergb-tray").is_some_and(|tray| Command::new(tray).spawn().is_ok())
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
