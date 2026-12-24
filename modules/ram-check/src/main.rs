// SPDX-License-Identifier: GPL-2.0-or-later
//! Looks for the lighting controllers of RAM sticks and changes nothing.
//! The first step towards RAM lighting in freeRGB; run by hand, not by the
//! service. See PROVENANCE.md.
#![cfg_attr(not(windows), allow(dead_code))]

mod check;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ram-check only works on Windows.");
    std::process::exit(1);
}
