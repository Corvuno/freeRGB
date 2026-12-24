// SPDX-License-Identifier: GPL-2.0-or-later
//! The Windows side: PawnIO, administrator rights and the result file.
//! PawnIO's function names and argument layout follow OpenRGB's
//! i2c_smbus_pawnio.cpp and the documentation in SmbusPIIX4.p.
#![allow(unsafe_code)]

use crate::check::{allowed, look, report, Bus, BusError, Request};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::core::{s, w, HRESULT, PCSTR, PCWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, RtlNtStatusToDosError, HANDLE, INVALID_HANDLE_VALUE, STATUS_NO_SUCH_DEVICE,
    WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};
use windows_sys::Win32::System::Threading::{CreateMutexA, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Signed by the PawnIO author, unchanged. Only runs on AMD's SMBus.
const MODULE: &[u8] = include_bytes!("../third_party/SmbusPIIX4.bin");
/// The lock that monitoring and lighting programs share for this bus.
const LOCK: PCSTR = s!("Global\\Access_SMBUS.HTP.Method");
const LOCK_WAIT_MS: u32 = 2000;
const ACCESS_DENIED: HRESULT = 0x8007_0005_u32 as HRESULT;
/// Parts of names of programs that may drive RAM lighting themselves.
const LIGHTING: [&str; 10] = [
    "aura",
    "openrgb",
    "signalrgb",
    "icue",
    "armoury",
    "asus_framework",
    "lightingservice",
    "aacambient",
    "trident",
    "mysticlight",
];

type Open = unsafe extern "system" fn(*mut HANDLE) -> HRESULT;
type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> HRESULT;
type Execute = unsafe extern "system" fn(
    HANDLE,
    PCSTR,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> HRESULT;
type Close = unsafe extern "system" fn(HANDLE) -> HRESULT;

pub fn main() {
    // SAFETY: no arguments, no preconditions.
    if unsafe { IsUserAnAdmin() } == 0 {
        if !restart_as_admin() {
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

fn wait() {
    println!("\nPress Enter to close.");
    let _ = std::io::stdin().read_line(&mut String::new());
}

fn save(text: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()?
        .with_file_name("ram-check.txt");
    [beside, std::env::temp_dir().join("ram-check.txt")]
        .into_iter()
        .find(|path| std::fs::write(path, text).is_ok())
}

fn run() -> Result<String, String> {
    let busy = lighting_programs()?;
    if !busy.is_empty() {
        return Err(format!(
            "Close these first, they can control the RAM at the same time: {}\n\
             If one has no window, end it in Task Manager.",
            busy.join(", ")
        ));
    }
    let mut bus = PawnBus::open()?;
    Ok(report(&look(&mut bus)))
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn restart_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = wide(&exe);
    // SAFETY: all strings end in a zero and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("runas"),
            exe.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

fn drives_lights(program: &str) -> bool {
    let name = program.to_lowercase();
    // ASUS Aura runs one part per kind of device, such as
    // Aac3572DramHal_x86.exe for RAM. They can run without LightingService.
    (name.starts_with("aac") && name.contains("hal"))
        || LIGHTING.iter().any(|part| name.contains(part))
}

fn lighting_programs() -> Result<Vec<String>, String> {
    // SAFETY: the entry carries its size as required, the handle is closed below.
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return Err("Could not see which programs are running.".into());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut names = Vec::new();
        let mut more = Process32FirstW(list, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if drives_lights(&name) && !names.contains(&name) {
                names.push(name);
            }
            more = Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
        Ok(names)
    }
}

/// A text from a part of the registry that only administrators can change.
fn machine_setting(key: PCWSTR, name: PCWSTR, view: u32) -> Option<PathBuf> {
    let mut buffer = [0u16; 1024];
    let mut bytes = size_of_val(&buffer) as u32;
    // SAFETY: `key` and `name` are literals from `w!`; `bytes` is the size of
    // `buffer`; RRF_RT_REG_SZ adds the final zero.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_SZ | view,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let end = buffer.iter().position(|&c| c == 0)?;
    let text = String::from_utf16(&buffer[..end]).ok()?;
    (status == 0).then(|| PathBuf::from(text.trim_matches('"')))
}

/// Where PawnIO's own setup put it: the place it registered, or Program
/// Files. Never from a user's folder or environment, because the library runs
/// with administrator rights here.
fn library() -> Option<PathBuf> {
    let setup = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawnIO");
    let windows = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion");
    let folder = w!("InstallLocation");
    [
        machine_setting(setup, folder, RRF_SUBKEY_WOW6464KEY),
        machine_setting(setup, folder, RRF_SUBKEY_WOW6432KEY),
        machine_setting(windows, w!("ProgramFilesDir"), RRF_SUBKEY_WOW6464KEY)
            .map(|files| files.join("PawnIO")),
    ]
    .into_iter()
    .flatten()
    .map(|folder| folder.join("PawnIOLib.dll"))
    .find(|file| file.is_absolute() && file.is_file())
}

struct PawnBus {
    handle: HANDLE,
    lock: HANDLE,
    execute: Execute,
    close: Close,
}

impl PawnBus {
    fn open() -> Result<Self, String> {
        let file = library()
            .ok_or("PawnIO is not installed. Get it from https://pawnio.eu and run this again.")?;
        let file = wide(&file);
        // SAFETY: the signatures match PawnIOLib.h; the library stays loaded
        // until the program ends, so the function pointers stay valid.
        unsafe {
            let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
            let library = LoadLibraryExW(file.as_ptr(), null_mut(), flags);
            if library.is_null() {
                return Err("PawnIO is installed but its library could not be loaded.".into());
            }
            let missing = "This PawnIO version is not usable. Install the current one.";
            let open: Open =
                std::mem::transmute(GetProcAddress(library, s!("pawnio_open")).ok_or(missing)?);
            let load: Load =
                std::mem::transmute(GetProcAddress(library, s!("pawnio_load")).ok_or(missing)?);
            let execute: Execute =
                std::mem::transmute(GetProcAddress(library, s!("pawnio_execute")).ok_or(missing)?);
            let close: Close =
                std::mem::transmute(GetProcAddress(library, s!("pawnio_close")).ok_or(missing)?);

            let mut handle = null_mut();
            let status = open(&mut handle);
            if status == ACCESS_DENIED {
                return Err("PawnIO refused access although this runs as administrator.".into());
            }
            if status < 0 {
                return Err(format!(
                    "PawnIO is installed but not running (0x{status:08X}). Restart the PC and try again."
                ));
            }
            let lock = CreateMutexA(null(), 0, LOCK);
            let bus = Self {
                handle,
                lock,
                execute,
                close,
            };
            if lock.is_null() {
                return Err(
                    "Could not get the lock that programs share for the RAM connection.".into(),
                );
            }
            let turn = bus.turn()?;
            let status = load(handle, MODULE.as_ptr(), MODULE.len());
            if status < 0 {
                return Err(format!(
                    "PawnIO could not open the RAM connection of this board (0x{status:08X})."
                ));
            }
            drop(turn);
            Ok(bus)
        }
    }

    fn turn(&self) -> Result<Turn, String> {
        // SAFETY: `lock` is a valid mutex handle for the life of `self`.
        match unsafe { WaitForSingleObject(self.lock, LOCK_WAIT_MS) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Turn(self.lock)),
            _ => Err("another program kept the RAM connection busy".into()),
        }
    }

    fn call<const O: usize>(&self, name: PCSTR, input: &[u64]) -> Result<[u64; O], HRESULT> {
        let mut out = [0; O];
        let mut returned = 0;
        // SAFETY: lengths are counted in elements, as PawnIOLib.h asks.
        let status = unsafe {
            (self.execute)(
                self.handle,
                name,
                input.as_ptr(),
                input.len(),
                out.as_mut_ptr(),
                O,
                &mut returned,
            )
        };
        if status < 0 {
            Err(status)
        } else {
            Ok(out)
        }
    }

    /// `turn` proves that the shared lock is held.
    fn exchange(&self, _turn: &Turn, address: u8, request: Request) -> Result<u8, BusError> {
        if !allowed(address, request) {
            return Err(BusError::Failed("refused by the program itself".into()));
        }
        let input = packed(address, request);
        match self.call::<5>(s!("ioctl_smbus_xfer"), &input) {
            Ok(out) => Ok(out[0] as u8),
            Err(code) if code == no_answer() => Err(BusError::NoAnswer),
            Err(code) => Err(BusError::Failed(format!(
                "{request:?} failed (0x{code:08X})"
            ))),
        }
    }
}

/// The code PawnIO returns when nothing answers at an address. Its library
/// asks Windows for the translation, and Windows versions differ in it.
fn no_answer() -> HRESULT {
    // SAFETY: a pure table lookup.
    let code = unsafe { RtlNtStatusToDosError(STATUS_NO_SUCH_DEVICE) };
    (0x8007_0000 | code & 0xFFFF) as HRESULT
}

/// Address, direction (1 = read), command, kind of exchange, then the data.
fn packed(address: u8, request: Request) -> [u64; 9] {
    const READ: u64 = 1;
    const WRITE: u64 = 0;
    const BYTE: u64 = 1;
    const BYTE_DATA: u64 = 2;
    const WORD_DATA: u64 = 3;
    let (direction, command, kind, data) = match request {
        Request::Presence => (READ, 0, BYTE, 0),
        Request::Read(register) => (READ, register.into(), BYTE_DATA, 0),
        Request::Selected => (READ, 0x81, BYTE_DATA, 0),
        // The controller wants the high byte first, the bus sends the low one first.
        Request::Select(register) => (WRITE, 0x00, WORD_DATA, register.swap_bytes().into()),
    };
    [address.into(), direction, command, kind, data, 0, 0, 0, 0]
}

impl Bus for PawnBus {
    fn run(&mut self, address: u8, requests: &[Request]) -> Result<u8, BusError> {
        let turn = self.turn().map_err(BusError::Failed)?;
        // The board has several connections behind one switch; the RAM is on
        // the first. -1 only asks where the switch is, it is never moved.
        let [port] = self
            .call::<1>(s!("ioctl_piix4_port_sel"), &[u64::MAX])
            .map_err(|code| BusError::Failed(format!("reading the port failed (0x{code:08X})")))?;
        if port != 0 {
            return Err(BusError::Failed(format!(
                "another program left the board on connection {port}; restart the PC and try again"
            )));
        }
        let mut last = 0;
        for &request in requests {
            last = self.exchange(&turn, address, request)?;
        }
        Ok(last)
    }
}

impl Drop for PawnBus {
    fn drop(&mut self) {
        // SAFETY: both handles belong to this value and are closed once.
        unsafe {
            (self.close)(self.handle);
            if !self.lock.is_null() {
                CloseHandle(self.lock);
            }
        }
    }
}

struct Turn(HANDLE);
impl Drop for Turn {
    fn drop(&mut self) {
        // SAFETY: made only by the thread that took the mutex.
        unsafe { ReleaseMutex(self.0) };
    }
}

const _: () = assert!(size_of::<*const c_void>() == 8, "PawnIO is 64-bit only");

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{
        STATUS_DEVICE_BUSY, STATUS_INVALID_PARAMETER, STATUS_IO_DEVICE_ERROR, STATUS_IO_TIMEOUT,
        STATUS_NOT_SUPPORTED,
    };

    #[test]
    fn programs_that_may_drive_ram_lighting_are_noticed() {
        for name in [
            "OpenRGB.exe",
            "SignalRgbService.exe",
            "LightingService.exe",
            "Aac3572DramHal_x86.exe",
            "Aac3572MbHal_x86.exe",
            "AacKingstonDramHal_x64.exe",
            "AuraServiceSetting.exe",
        ] {
            assert!(drives_lights(name), "{name}");
        }
        for name in [
            "freergbd.exe",
            "lghub_agent.exe",
            "HWiNFO64.EXE",
            "AsusFanControlService.exe",
            "audiodg.exe",
        ] {
            assert!(!drives_lights(name), "{name}");
        }
    }

    #[test]
    fn exchanges_are_packed_as_the_pawnio_module_expects() {
        assert_eq!(packed(0x70, Request::Presence)[..5], [0x70, 1, 0, 1, 0]);
        assert_eq!(
            packed(0x70, Request::Read(0xA3))[..5],
            [0x70, 1, 0xA3, 2, 0]
        );
        assert_eq!(
            packed(0x71, Request::Select(0x1C02))[..5],
            [0x71, 0, 0, 3, 0x021C]
        );
        assert_eq!(packed(0x71, Request::Selected)[..5], [0x71, 1, 0x81, 2, 0]);
    }

    #[test]
    fn no_answer_differs_from_the_faults_that_must_stop_the_check() {
        let code = |status| {
            // SAFETY: a pure table lookup.
            (0x8007_0000 | unsafe { RtlNtStatusToDosError(status) }) as HRESULT
        };
        // The other errors SmbusPIIX4.p can return for an exchange.
        for fault in [
            STATUS_IO_TIMEOUT,
            STATUS_IO_DEVICE_ERROR,
            STATUS_DEVICE_BUSY,
            STATUS_NOT_SUPPORTED,
            STATUS_INVALID_PARAMETER,
        ] {
            assert_ne!(code(fault), no_answer());
        }
    }
}
