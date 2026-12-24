// SPDX-License-Identifier: GPL-2.0-or-later
//! Looks for the lighting controllers of RAM sticks and changes nothing.
//! Run by hand. See PROVENANCE.md.

#[cfg(windows)]
use freergb_ram_lights::{
    bus::Limits,
    check::{look, report},
    windows::{is_admin, lighting_programs, restart_as_admin, PawnBus},
};
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
fn main() {
    if !is_admin() {
        if !restart_as_admin("") {
            println!("The check needs administrator rights to reach the RAM. Nothing was done.");
            wait();
        }
        return;
    }
    println!(
        "freeRGB RAM CHECK\n\nOnly looks for the sticks. Changes no colours and saves nothing.\n"
    );
    let result = match run() {
        Ok(text) => text,
        Err(why) => format!("The check did not start.\n{why}\n"),
    };
    println!("{result}");
    let text = format!(
        "freeRGB ram-check {}\r\n\r\n{}",
        env!("CARGO_PKG_VERSION"),
        result.replace('\n', "\r\n")
    );
    match save(&text) {
        Some(path) => println!("Saved in {}", path.display()),
        None => println!("The result could not be saved. Please take a screenshot."),
    }
    wait();
}

#[cfg(windows)]
fn wait() {
    println!("\nPress Enter to close.");
    let _ = std::io::stdin().read_line(&mut String::new());
}

#[cfg(windows)]
fn save(text: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()?
        .with_file_name("ram-check.txt");
    [beside, std::env::temp_dir().join("ram-check.txt")]
        .into_iter()
        .find(|path| std::fs::write(path, text).is_ok())
}

#[cfg(windows)]
fn run() -> Result<String, String> {
    let busy = lighting_programs()?;
    if !busy.is_empty() {
        return Err(format!(
            "Close these first, they can control the RAM at the same time: {}\n\
             If one has no window, end it in Task Manager.",
            busy.join(", ")
        ));
    }
    let mut bus = PawnBus::open(Limits::Look)?;
    Ok(report(&look(&mut bus)))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ram-check only works on Windows.");
    std::process::exit(1);
}
