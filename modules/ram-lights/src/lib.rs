// SPDX-License-Identifier: GPL-2.0-or-later
//! RAM lighting on AMD boards. See PROVENANCE.md for what may be sent.
#![cfg_attr(not(windows), allow(dead_code))]

pub mod bus;
pub mod check;
pub mod lights;
pub mod protocol;
#[cfg(windows)]
pub mod windows;
