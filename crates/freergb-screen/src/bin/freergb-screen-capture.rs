#[cfg(target_os = "linux")]
fn main() {
    let argument = std::env::args().nth(1).unwrap_or_default();
    if let Err(error) = freergb_screen::run_linux_helper(&argument) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
