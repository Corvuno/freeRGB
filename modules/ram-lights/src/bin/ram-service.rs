// SPDX-License-Identifier: GPL-2.0-or-later
//! Lights the RAM for freeRGB. `--install` sets it up as a Windows service
//! (with `--give-addresses` it may separate sticks that share one address),
//! `--remove` takes it away again. `--console` runs it in a window, for tests.

#[cfg(windows)]
fn main() {
    use freergb_ram_lights::windows::{is_admin, restart_as_admin, service};
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|a| a == name);
    if has("--service") {
        service::dispatch();
        return;
    }
    if has("--console") {
        service::serve();
        return;
    }
    let (install, remove) = (has("--install"), has("--remove"));
    if install == remove {
        println!(
            "ram-service --install [{}] | --remove",
            service::GIVE_ADDRESSES
        );
        std::process::exit(2);
    }
    if !is_admin() {
        // The new window does the work; this one cannot see how it went.
        std::process::exit(if restart_as_admin(&arguments.join(" ")) {
            0
        } else {
            1
        });
    }
    let result = if install {
        service::install(has(service::GIVE_ADDRESSES))
    } else {
        service::remove()
    };
    if let Err(why) = result {
        println!("RAM lighting: {why}.\n\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ram-service only works on Windows.");
    std::process::exit(1);
}
