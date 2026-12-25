//! Starts and stops the background service. On Windows the launcher starts it
//! before the window; on Linux, where packages and the AppImage open the window
//! directly, the window does. The service then runs on its own and stays when
//! the window closes. Start at login is an XDG autostart entry of the user.

use crate::ctx::{on_ui, Ctx};
use crate::i18n::t;
use crate::ui::{Service, ServiceState};
use freergb_client::ClientError;
use serde_json::Value;
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

pub const AUTOSTART: &str = "--autostart";
/// Leaves time to switch freeRGB off if it ever harms the start of the
/// computer; the launcher waits as long on Windows. See `docs/COOLING_SAFETY.md`.
const AUTOSTART_DELAY: Duration = Duration::from_secs(45);
/// The service opens the devices before it answers.
const PATIENCE: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_millis(200);
/// `freergb_daemon::ipc::ALREADY_RUNNING`
const ALREADY_RUNNING: i32 = 4;

fn version() -> Result<String, ClientError> {
    let reply = freergb_client::call("daemon.version", Value::Null)?;
    Ok(reply["daemon_version"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

/// Nobody listens, as opposed to a busy service that answers late.
fn absent() -> bool {
    matches!(version(), Err(ClientError::Connect(_)))
}

/// Next to this program, as every package installs it.
pub fn sibling(name: &str) -> Option<PathBuf> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// The AppImage file this program runs from. Other programs' AppImages leave
/// the same variables behind, so the program must lie inside the mount.
fn appimage() -> Option<PathBuf> {
    let mount = PathBuf::from(std::env::var_os("APPDIR")?)
        .canonicalize()
        .ok()?;
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let inside = std::env::current_exe().ok()?.starts_with(mount);
    (inside && image.is_file()).then_some(image)
}

fn cache_dir() -> Option<PathBuf> {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    let dir = root.join("freergb");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn log_path() -> Option<PathBuf> {
    cfg!(target_os = "linux")
        .then(cache_dir)?
        .map(|dir| dir.join("service.log"))
}

fn command() -> Option<Command> {
    if !cfg!(target_os = "linux") {
        let mut command = Command::new(sibling("freergb-launcher")?);
        command.arg("--daemon-only");
        return Some(command);
    }
    let Some(image) = appimage() else {
        return sibling("freergbd").map(Command::new);
    };
    // The mount of this window vanishes with it, so the service gets its own.
    let mut command = Command::new(image);
    command.arg("--daemon").env_remove("LD_LIBRARY_PATH");
    // Without FUSE the AppImage unpacks itself, and the first process that ends
    // deletes the folder, which is the same for every process with one TMPDIR.
    let unpacked = std::env::var_os("APPDIR")
        .is_some_and(|dir| dir.to_string_lossy().contains("appimage_extracted_"));
    if let Some(dir) = cache_dir().filter(|_| unpacked) {
        command
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .env("TMPDIR", dir);
    }
    Some(command)
}

/// Starts the service detached from this window and its terminal.
fn spawn() -> std::io::Result<Child> {
    let mut command =
        command().ok_or_else(|| std::io::Error::other("freergbd is not installed"))?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0).current_dir("/");
    }
    if let Some(log) = log_path().and_then(|path| std::fs::File::create(path).ok()) {
        command
            .env("NO_COLOR", "1")
            .stdout(log.try_clone()?)
            .stderr(log);
    }
    command.spawn()
}

/// The part of the service's output that says why it ended.
fn reason(log: &str) -> Option<String> {
    let lines: Vec<_> = log
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines
        .iter()
        .rposition(|line| line.starts_with("Error:"))
        .unwrap_or(lines.len().checked_sub(1)?);
    let text = lines[start..].join(" ");
    Some(text.trim_start_matches("Error:").trim().to_owned())
}

/// Starts the service and waits until it answers. Blocks.
fn start() -> Result<(), String> {
    let deadline = Instant::now() + PATIENCE;
    let mut child = None;
    while Instant::now() < deadline {
        if !absent() {
            return Ok(());
        }
        let running = match &mut child {
            None => child.insert(spawn().map_err(|error| error.to_string())?),
            Some(running) => running,
        };
        match running.try_wait() {
            // Another one is about to answer, or about to end and make room.
            Ok(Some(status)) if status.code() == Some(ALREADY_RUNNING) => child = None,
            // The launcher ends once it has started the service.
            Ok(Some(status)) if !(cfg!(windows) && status.success()) => {
                let log = log_path().and_then(|path| std::fs::read_to_string(path).ok());
                return Err(log
                    .as_deref()
                    .and_then(reason)
                    .unwrap_or_else(|| status.to_string()));
            }
            _ => {}
        }
        std::thread::sleep(TICK);
    }
    Err(String::new())
}

fn stop() -> Result<(), String> {
    freergb_client::call("daemon.shutdown", Value::Null).map_err(|error| error.to_string())?;
    let deadline = Instant::now() + PATIENCE;
    while !absent() {
        if Instant::now() > deadline {
            return Err(String::new());
        }
        std::thread::sleep(TICK);
    }
    Ok(())
}

/// Before a window opens: replaces a service that an earlier version left
/// running, and starts it if there is none.
fn start_current() -> Result<(), String> {
    if version().is_ok_and(|running| running != env!("CARGO_PKG_VERSION")) {
        stop()?;
    }
    start()
}

/// Whether opening the window starts the service. Not in debug builds: a
/// developer's window must never open real devices by itself.
fn automatic() -> bool {
    cfg!(all(target_os = "linux", not(debug_assertions)))
}

/// For the previous GUI, which cannot start the service itself.
pub fn start_for_legacy() {
    if automatic() && absent() {
        if let Err(error) = spawn() {
            eprintln!("cannot start the freeRGB service: {error}");
        }
    }
}

/// `--autostart`: becomes the service, without a window.
pub fn autostart() -> ExitCode {
    std::thread::sleep(AUTOSTART_DELAY);
    if !absent() {
        return ExitCode::SUCCESS;
    }
    // The login session follows this process, and so does an AppImage's mount.
    #[cfg(unix)]
    if let Some(path) = sibling("freergbd") {
        use std::os::unix::process::CommandExt;
        eprintln!("cannot start freergbd: {}", Command::new(path).exec());
    }
    ExitCode::FAILURE
}

/// Quotes a program path for the `Exec` key of a desktop entry.
fn exec_quoted(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            // Escaped for the argument and once more for the string value.
            '"' | '`' | '$' => out.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out + "\""
}

fn login_entry(program: &Path) -> Option<String> {
    let path = program.to_str().filter(|path| !path.contains('\n'))?;
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=freeRGB\nComment=Starts the freeRGB service without a window\n\
         TryExec={}\nExec={} {AUTOSTART}\nIcon=freergb\nTerminal=false\nNoDisplay=true\n",
        path.replace('\\', "\\\\"),
        exec_quoted(path),
    ))
}

fn login_path() -> Option<PathBuf> {
    Some(
        crate::prefs::config_root()?
            .parent()?
            .join("autostart/freergb.desktop"),
    )
}

/// A user who enabled the systemd unit by hand has start at login already.
fn unit_link() -> Option<PathBuf> {
    let link = crate::prefs::config_root()?
        .parent()?
        .join("systemd/user/default.target.wants/freergbd.service");
    link.is_symlink().then_some(link)
}

fn entry_active(text: &str) -> bool {
    // Desktop settings switch entries off with these keys.
    !text.lines().any(|line| {
        let line = line.replace(' ', "").to_ascii_lowercase();
        line == "hidden=true" || line == "x-gnome-autostart-enabled=false"
    })
}

fn login_enabled() -> bool {
    unit_link().is_some()
        || login_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .is_some_and(|text| entry_active(&text))
}

fn set_login(on: bool) -> std::io::Result<()> {
    let missing = || std::io::Error::from(std::io::ErrorKind::NotFound);
    let path = login_path().ok_or_else(missing)?;
    if on {
        let program = appimage().map_or_else(std::env::current_exe, Ok)?;
        let entry = login_entry(&program).ok_or_else(missing)?;
        if std::fs::read_to_string(&path).is_ok_and(|old| old == entry) {
            return Ok(());
        }
        std::fs::create_dir_all(path.parent().ok_or_else(missing)?)?;
        return std::fs::write(path, entry);
    }
    if let Some(link) = unit_link() {
        std::fs::remove_file(link)?;
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Inside Flatpak neither autostart entries nor system files are ours to write.
pub fn sandboxed() -> bool {
    Path::new("/.flatpak-info").exists()
}

fn run(ctx: &Ctx, busy: ServiceState, task: fn() -> Result<(), String>) {
    let ui = ctx.ui();
    let g = ui.global::<Service>();
    if g.get_state() != ServiceState::Idle {
        return;
    }
    g.set_state(busy);
    g.set_problem("".into());
    std::thread::spawn(move || {
        let result = task();
        on_ui(move |ctx| {
            let ui = ctx.ui();
            let g = ui.global::<Service>();
            g.set_state(ServiceState::Idle);
            if let Err(error) = result {
                g.set_problem(if error.is_empty() {
                    t("service.noAnswer").into()
                } else {
                    error.into()
                });
            }
            ctx.wake();
        });
    });
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Service>();
    let linux = cfg!(target_os = "linux");
    g.set_can_start(command().is_some());
    g.set_managed(linux);
    g.set_login_available(linux && !sandboxed());
    let login = linux && login_enabled();
    g.set_login(login);
    if automatic() && login && unit_link().is_none() {
        // The AppImage may have moved since.
        if let Err(error) = set_login(true) {
            eprintln!("cannot update start at login: {error}");
        }
    }
    let c = ctx.clone();
    g.on_start(move || run(&c, ServiceState::Starting, start));
    let c = ctx.clone();
    g.on_stop(move || run(&c, ServiceState::Stopping, stop));
    let c = ctx.clone();
    g.on_set_login(move |on| {
        if let Err(error) = set_login(on) {
            c.toast_error(&error.to_string());
        }
        c.ui().global::<Service>().set_login(login_enabled());
    });
    ctx.on_slice(|ctx, slice, value| {
        if slice == "connection" && value["connected"] == true {
            ctx.ui().global::<Service>().set_problem("".into());
        }
    });
    if automatic() {
        run(ctx, ServiceState::Starting, start_current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_the_error_or_the_last_line() {
        let log = "INFO starting\nError: no state\n\nCaused by:\n    disk full\n";
        assert_eq!(reason(log).unwrap(), "no state Caused by: disk full");
        let missing = "freergbd: error while loading shared libraries: libudev.so.1\n";
        assert_eq!(reason(missing).unwrap(), missing.trim());
        assert_eq!(reason("\n"), None);
    }

    #[test]
    fn login_entries_survive_unusual_paths() {
        let entry = login_entry(Path::new("/home/a b/100%/$x\"`\\.AppImage")).unwrap();
        assert!(
            entry.contains(r#"Exec="/home/a b/100%%/\\$x\\"\\`\\\\.AppImage" --autostart"#),
            "{entry}"
        );
        assert!(entry.contains(r#"TryExec=/home/a b/100%/$x"`\\.AppImage"#));
        assert!(login_entry(Path::new("/a\nExec=evil")).is_none());
    }

    #[test]
    fn desktop_settings_can_switch_the_entry_off() {
        let entry = login_entry(Path::new("/usr/bin/freergb-gui")).unwrap();
        assert!(entry_active(&entry));
        assert!(!entry_active(&(entry.clone() + "Hidden=true\n")));
        assert!(!entry_active(
            &(entry + "X-GNOME-Autostart-enabled = false\n")
        ));
    }
}
