//! Per-user installation entry point: starts the daemon if needed, then the GUI.
#![cfg_attr(windows, windows_subsystem = "windows")]
use freergb_client::{mainboard::installed_library, startlog};
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

const PROGRAM: &str = "freergb-launcher";

const AUTOSTART_DELAY: Duration = Duration::from_secs(45);
/// A window that lives this long has opened.
const WINDOW_OPENED: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Options {
    demo: bool,
    daemon_only: bool,
    legacy: bool,
    autostart: bool,
    mainboard_library: Option<std::ffi::OsString>,
    asus_aura: bool,
    asus_argb_leds: Option<std::ffi::OsString>,
}

fn options(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Options, &'static str> {
    let mut options = Options::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--demo" {
            options.demo = true;
        }
        if arg == "--daemon-only" {
            options.daemon_only = true;
        }
        // `--classic` is what old shortcuts to the egui client pass.
        if arg == "--legacy" || arg == "--classic" {
            options.legacy = true;
        }
        if arg == "--autostart" {
            options.autostart = true;
        }
        if arg == "--mainboard-library" {
            options.mainboard_library = Some(
                args.next()
                    .ok_or("--mainboard-library requires a directory")?,
            );
        }
        if arg == "--enable-asus-aura" {
            options.asus_aura = true;
        }
        if arg == "--asus-argb-leds" {
            options.asus_argb_leds = Some(
                args.next()
                    .ok_or("--asus-argb-leds requires four comma-separated counts")?,
            );
        }
    }
    if options.demo
        && (options.mainboard_library.is_some()
            || options.asus_aura
            || options.asus_argb_leds.is_some())
    {
        return Err("demo mode cannot enable motherboard access");
    }
    if options.asus_argb_leds.is_some() && !options.asus_aura {
        return Err("ARGB counts require --enable-asus-aura");
    }
    Ok(options)
}

fn main() -> ExitCode {
    startlog::begin(PROGRAM, env!("CARGO_PKG_VERSION"));
    let quiet = std::env::args_os().any(|arg| arg == "--daemon-only");
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            startlog::note(PROGRAM, &format!("failed: {error}"));
            eprintln!("{PROGRAM}: {error}");
            if !quiet {
                tell(&error.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

/// This program has no window, so an error would otherwise go unnoticed.
fn tell(error: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let log = startlog::path().map(|path| path.display().to_string());
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command"])
            .arg(
                "Add-Type -AssemblyName System.Windows.Forms; \
                 [void][System.Windows.Forms.MessageBox]::Show($env:FREERGB_TEXT, 'freeRGB', 'OK', 'Error')",
            )
            .env(
                "FREERGB_TEXT",
                format!(
                    "freeRGB could not be opened.\n\n{error}\n\nLog: {}",
                    log.unwrap_or_default()
                ),
            )
            // Module folders of PowerShell 7 would hide basic commands.
            .env_remove("PSModulePath")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
    }
    #[cfg(not(windows))]
    let _ = error;
}

/// Whether the window crashed: a Rust panic or a Windows exception. Its own
/// errors end with 1 after it has told the user, and Setup closes it with -1.
fn crashed(code: Option<i32>) -> bool {
    code.is_some_and(|code| code == 101 || (code as u32) >> 28 == 0xC)
}

/// A graphics driver can take the window down before it says anything. Then it
/// is opened once more, drawn by the processor.
fn watch(mut window: Child, reopen: impl FnOnce() -> std::io::Result<Child>) -> Result<(), String> {
    let end = Instant::now() + WINDOW_OPENED;
    while Instant::now() < end {
        match window.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Ok(Some(status)) if crashed(status.code()) => {
                startlog::note(
                    PROGRAM,
                    &format!("the window crashed ({status}), trying without the graphics card"),
                );
                return reopen().map(drop).map_err(|error| error.to_string());
            }
            _ => break,
        }
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = options(std::env::args_os().skip(1))?;
    let directory = std::env::current_exe()?
        .parent()
        .ok_or("missing executable directory")?
        .to_owned();
    if !options.demo && options.mainboard_library.is_none() {
        options.mainboard_library = installed_library(&directory);
    }
    let executable = |name: &str| {
        directory.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        })
    };
    if options.autostart {
        // Windows is still loading drivers right after sign-in. Waiting also
        // leaves time to switch freeRGB off if it ever causes trouble.
        std::thread::sleep(AUTOSTART_DELAY);
    }
    if freergb_client::call("daemon.version", serde_json::Value::Null).is_ok() {
        // It may have been started before motherboard support was set up.
        if options.mainboard_library.is_some() {
            let _ = freergb_client::call("cooling.mainboard.enable", serde_json::Value::Null);
        }
    } else {
        let mut command = Command::new(executable("freergbd"));
        if options.demo {
            command.args(["--no-hardware", "--virtual-device"]);
        }
        if let Some(library) = options.mainboard_library {
            command.arg("--mainboard-library").arg(library);
        }
        if options.asus_aura {
            command.arg("--enable-asus-aura");
        }
        if let Some(counts) = options.asus_argb_leds {
            command.arg("--asus-argb-leds").arg(counts);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        // The window can say that the service is missing and start it again.
        match command.spawn() {
            Ok(_) => startlog::note(PROGRAM, "service started"),
            Err(error) if options.daemon_only => return Err(error.into()),
            Err(error) => {
                startlog::note(PROGRAM, &format!("the service did not start: {error}"));
            }
        }
    }
    // Tray icon next to the service (single instance per session; the tray
    // itself refuses a second copy). Not in the demo, which has no real service.
    let tray = executable("freergb-tray");
    if !options.demo && tray.is_file() {
        let _ = Command::new(tray).spawn();
    }
    if !options.daemon_only {
        let gui = if options.legacy {
            "freergb-gui-legacy"
        } else {
            "freergb-gui"
        };
        let path = executable(gui);
        let window = Command::new(&path)
            .spawn()
            .map_err(|error| format!("{}: {error}", path.display()))?;
        startlog::note(PROGRAM, &format!("{gui} started"));
        watch(window, || {
            Command::new(&path)
                .env("FREERGB_SOFTWARE_RENDERER", "retry")
                .spawn()
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_crash_opens_the_window_again() {
        for closed in [Some(0), Some(1), Some(-1), None] {
            assert!(!crashed(closed));
        }
        // Access violation (0xC0000005) and Rust panic.
        assert!(crashed(Some(-1_073_741_819)) && crashed(Some(101)));
    }
    #[test]
    fn launch_modes_are_explicit() {
        let parse = |args: &[&str]| options(args.iter().map(std::ffi::OsString::from)).unwrap();
        assert!(!parse(&[]).daemon_only);
        assert!(!parse(&[]).legacy);
        assert!(parse(&["--classic"]).legacy && parse(&["--legacy"]).legacy);
        assert!(!parse(&["--classic"]).daemon_only);
        let manual = parse(&["--daemon-only"]);
        assert!(manual.daemon_only && !manual.autostart);
        let boot = parse(&["--daemon-only", "--autostart"]);
        assert!(boot.daemon_only && boot.autostart);
    }
    #[test]
    fn motherboard_option_is_explicit_and_cannot_enable_hardware_in_demo() {
        let parse = |args: &[&str]| options(args.iter().map(std::ffi::OsString::from));
        assert!(parse(&[]).unwrap().mainboard_library.is_none());
        assert!(parse(&["--mainboard-library"]).is_err());
        assert!(parse(&["--demo", "--enable-asus-aura"]).is_err());
        assert!(parse(&["--asus-argb-leds", "1,2,3,4"]).is_err());
        assert!(
            parse(&["--enable-asus-aura", "--asus-argb-leds", "1,2,3,4"])
                .unwrap()
                .asus_aura
        );
        assert!(parse(&["--demo", "--mainboard-library", "C:\\LHM"]).is_err());
        assert_eq!(
            parse(&["--mainboard-library", "C:\\LHM files"])
                .unwrap()
                .mainboard_library
                .unwrap(),
            "C:\\LHM files"
        );
    }
}
