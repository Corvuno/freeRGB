// SPDX-License-Identifier: GPL-2.0-or-later
#![allow(unsafe_code)]

mod pawnio;
mod programs;
pub mod service;

pub use pawnio::PawnBus;
pub use programs::lighting_programs;

use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::core::{w, PCWSTR};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn is_admin() -> bool {
    // SAFETY: no arguments, no preconditions.
    unsafe { IsUserAnAdmin() != 0 }
}

/// Starts this program again behind Windows' question for administrator
/// rights. False when the user said no.
pub fn restart_as_admin(arguments: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = wide(&exe);
    let arguments = wide(Path::new(arguments));
    // SAFETY: all strings end in a zero and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("runas"),
            exe.as_ptr(),
            arguments.as_ptr(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

/// Who may use something this program creates.
struct Access(SECURITY_ATTRIBUTES);

impl Access {
    /// `rules` in Windows' security descriptor language.
    fn new(rules: PCWSTR) -> Self {
        let mut descriptor = null_mut();
        // SAFETY: `rules` is a literal from `w!`; the result is freed in `drop`.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rules,
                1,
                &mut descriptor,
                null_mut(),
            )
        };
        // Without a descriptor Windows' own, stricter default applies.
        Self(SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        })
    }

    fn descriptor(&self) -> PSECURITY_DESCRIPTOR {
        self.0.lpSecurityDescriptor
    }

    fn attributes(&self) -> *const SECURITY_ATTRIBUTES {
        &self.0
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows with LocalAlloc, or null.
        unsafe { LocalFree(self.0.lpSecurityDescriptor) };
    }
}
