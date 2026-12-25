//! freeRGB Setup: self-written installer and uninstaller in the app's design.
//!
//! Usage (Inno-compatible switches are accepted for scripts, CI and updates):
//!   freergb-setup                               install, update or repair (payload must be attached)
//!   freergb-setup /VERYSILENT [/DIR="…"] [/TASKS=startmenu,desktopicon] [/LOG="…"] [/WITHMAINBOARD]
//!   unins000.exe /MAINBOARD                     set up motherboard fans and sensors only, for the app
//!   unins000.exe | freergb-setup --uninstall    remove (add /VERYSILENT for no window, /REMOVEDATA for profiles)
//!   freergb-setup --pack <dir> <out>            attach `<dir>` as payload, write `<out>`

#![cfg_attr(windows, windows_subsystem = "windows")]

mod i18n;
mod payload;
mod platform;
mod policy;
mod ui;
mod update_check;

use i18n::t;
use platform::{Options, Removal};
use std::path::PathBuf;

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.first().map(String::as_str) == Some("--pack") {
        let (Some(dir), Some(out)) = (args.get(1), args.get(2)) else {
            eprintln!("Usage: freergb-setup --pack <folder> <output>");
            std::process::exit(2);
        };
        let packed = std::env::current_exe()
            .and_then(|stub| payload::pack(&stub, dir.as_ref(), out.as_ref()));
        match packed {
            Ok(n) => println!("Packed {n} files -> {out}"),
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }

    let cli = policy::parse_cli(&args);
    let uninstall = cli.uninstall || platform::is_uninstaller_exe();

    #[cfg(windows)]
    if !platform::is_elevated() {
        // Silent runs never raise a UAC prompt; they fail like Inno's /VERYSILENT.
        if cli.silent {
            silent_log(&cli, &t("error.admin"));
            std::process::exit(5);
        }
        if !cli.elevated {
            // Declining the prompt ends setup; nothing works without the rights.
            platform::relaunch_elevated();
            return Ok(());
        }
    }

    #[cfg(windows)]
    if cli.only_mainboard {
        std::process::exit(platform::setup_mainboard());
    }

    if cli.silent {
        std::process::exit(run_silent(&cli, uninstall));
    }
    ui::run(uninstall)
}

fn silent_log(cli: &policy::Cli, line: &str) {
    if let Some(path) = &cli.log {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
    println!("{line}");
}

fn run_silent(cli: &policy::Cli, uninstall: bool) -> i32 {
    let report = |_: f32, msg: String| silent_log(cli, &msg);
    silent_log(cli, &format!("freeRGB Setup {}", platform::VERSION));
    let existing = platform::existing();
    let result = if uninstall {
        platform::installed_dir()
            .or(existing.map(|e| e.dir))
            .ok_or_else(|| std::io::Error::other(t("error.not_installed")))
            .and_then(|dir| {
                let removal = Removal {
                    silent: true,
                    data: cli.remove_data,
                    // Other programs may need it: never removed unasked.
                    driver: false,
                };
                platform::uninstall(&dir, removal, &report)
            })
    } else {
        // Inno defaults: Start menu on, desktop off; /TASKS replaces the set.
        let tasks = cli
            .tasks
            .clone()
            .unwrap_or_else(|| vec!["startmenu".into()]);
        let opts = Options {
            dir: cli
                .dir
                .clone()
                .map(PathBuf::from)
                .or(existing.map(|e| e.dir))
                .unwrap_or_else(platform::default_dir),
            start_menu: tasks.iter().any(|t| t == "startmenu"),
            desktop: tasks.iter().any(|t| t == "desktopicon"),
            autostart: true,
            mainboard: cli.with_mainboard,
            silent: true,
        };
        platform::install(&opts, &report)
    };
    match result {
        Ok(notices) => {
            for n in notices {
                silent_log(cli, &n);
            }
            0
        }
        Err(e) => {
            silent_log(cli, &e.to_string());
            1
        }
    }
}
