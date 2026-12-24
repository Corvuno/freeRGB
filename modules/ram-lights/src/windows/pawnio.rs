// SPDX-License-Identifier: GPL-2.0-or-later
//! The memory bus of AMD boards through PawnIO.
//! PawnIO's function names and argument layout follow OpenRGB's
//! i2c_smbus_pawnio.cpp and the documentation in SmbusPIIX4.p.

use super::{wide, Access};
use crate::bus::{allowed, Bus, BusError, Data, Limits, Request};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::core::{s, w, HRESULT, PCSTR, PCWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, RtlNtStatusToDosError, HANDLE, STATUS_NO_SUCH_DEVICE, WAIT_ABANDONED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexA, OpenMutexW, ReleaseMutex, WaitForSingleObject,
};

/// Signed by the PawnIO author, unchanged. Only runs on AMD's SMBus.
const MODULE: &[u8] = include_bytes!("../../third_party/SmbusPIIX4.bin");
/// The lock that monitoring and lighting programs share for this bus.
const LOCK: PCSTR = s!("Global\\Access_SMBUS.HTP.Method");
const LOCK_WAIT_MS: u32 = 2000;
const ACCESS_DENIED: HRESULT = 0x8007_0005_u32 as HRESULT;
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

pub fn program_files() -> Option<PathBuf> {
    machine_setting(
        w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion"),
        w!("ProgramFilesDir"),
        RRF_SUBKEY_WOW6464KEY,
    )
}

/// Where PawnIO's own setup put it: the place it registered, or Program
/// Files. Never from a user's folder or environment, because the library runs
/// with administrator rights here.
fn library() -> Option<PathBuf> {
    let setup = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawnIO");
    let folder = w!("InstallLocation");
    [
        machine_setting(setup, folder, RRF_SUBKEY_WOW6464KEY),
        machine_setting(setup, folder, RRF_SUBKEY_WOW6432KEY),
        program_files().map(|files| files.join("PawnIO")),
    ]
    .into_iter()
    .flatten()
    .map(|folder| folder.join("PawnIOLib.dll"))
    .find(|file| file.is_absolute() && file.is_file())
}

pub struct PawnBus {
    limits: Limits,
    handle: HANDLE,
    lock: HANDLE,
    execute: Execute,
    close: Close,
}

// SAFETY: PawnIO's handle may be used from any thread, and each `run` takes and
// gives back the lock on the thread that calls it.
unsafe impl Send for PawnBus {}

impl PawnBus {
    pub fn open(limits: Limits) -> Result<Self, String> {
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
            let lock = shared_lock();
            let bus = Self {
                limits,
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
    fn exchange(&self, turn: &Turn, address: u8, request: Request) -> Result<u8, BusError> {
        if !allowed(self.limits, address, request) {
            return Err(BusError::Failed("refused by the program itself".into()));
        }
        let mut last = 0;
        for transfer in transfers(request) {
            last = self
                .transfer(turn, address, transfer)
                .map_err(|e| match e {
                    BusError::Failed(code) => {
                        BusError::Failed(format!("{request:?} failed ({code})"))
                    }
                    none => none,
                })?;
        }
        Ok(last)
    }

    fn transfer(&self, _turn: &Turn, address: u8, mut input: [u64; 9]) -> Result<u8, BusError> {
        input[0] = address.into();
        match self.call::<5>(s!("ioctl_smbus_xfer"), &input) {
            Ok(out) => Ok(out[0] as u8),
            Err(code) if code == no_answer() => Err(BusError::NoAnswer),
            Err(code) => Err(BusError::Failed(format!("0x{code:08X}"))),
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

/// What goes over the bus, in PawnIO's layout: address (filled in later),
/// direction (1 = read), command, kind of exchange, then the data.
fn transfers(request: Request) -> Vec<[u64; 9]> {
    const READ: u64 = 1;
    const WRITE: u64 = 0;
    const BYTE: u64 = 1;
    const BYTE_DATA: u64 = 2;
    const WORD_DATA: u64 = 3;
    const BLOCK_DATA: u64 = 5;
    let one = |direction, command, kind, data| [0, direction, command, kind, data, 0, 0, 0, 0];
    // The controller wants the high byte first, the bus sends the low one first.
    let select = |register: u16| one(WRITE, 0x00, WORD_DATA, register.swap_bytes().into());
    match request {
        Request::Presence => vec![one(READ, 0, BYTE, 0)],
        Request::Read(register) => vec![one(READ, register.into(), BYTE_DATA, 0)],
        Request::Selected => vec![one(READ, 0x81, BYTE_DATA, 0)],
        Request::Select(register) => vec![select(register)],
        Request::Write(write) => {
            let (register, data) = write.parts();
            let data = match data {
                Data::Byte(value) => one(WRITE, 0x01, BYTE_DATA, value.into()),
                // The length comes first, then the bytes in order.
                Data::Three([a, b, c]) => {
                    let block = u64::from(u32::from_le_bytes([3, a, b, c]));
                    one(WRITE, 0x03, BLOCK_DATA, block)
                }
            };
            vec![select(register), data]
        }
    }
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

/// The lock, open to every program. A service's own default would shut out
/// programs of the user, and some of those then go ahead without the lock.
fn shared_lock() -> HANDLE {
    const MUTEX_MODIFY_STATE: u32 = 1;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // 0x1F0001 is MUTEX_ALL_ACCESS, WD is everyone.
    let access = Access::new(w!("D:(A;;0x1F0001;;;WD)"));
    // SAFETY: `access` lives until after the call.
    let lock = unsafe { CreateMutexA(access.attributes(), 0, LOCK) };
    if lock.is_null() {
        // It exists with narrower rights; waiting and releasing is enough.
        // SAFETY: no pointers but the name.
        return unsafe {
            OpenMutexW(
                SYNCHRONIZE | MUTEX_MODIFY_STATE,
                0,
                w!("Global\\Access_SMBUS.HTP.Method"),
            )
        };
    }
    lock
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
    use crate::bus::Write;
    use windows_sys::Win32::Foundation::{
        STATUS_DEVICE_BUSY, STATUS_INVALID_PARAMETER, STATUS_IO_DEVICE_ERROR, STATUS_IO_TIMEOUT,
        STATUS_NOT_SUPPORTED,
    };

    #[test]
    fn exchanges_are_packed_as_the_pawnio_module_expects() {
        let packed = |request| -> Vec<Vec<u64>> {
            transfers(request)
                .iter()
                .map(|t| t[1..5].to_vec())
                .collect()
        };
        assert_eq!(packed(Request::Presence), [[1, 0, 1, 0]]);
        assert_eq!(packed(Request::Read(0xA3)), [[1, 0xA3, 2, 0]]);
        assert_eq!(packed(Request::Select(0x1C02)), [[0, 0, 3, 0x021C]]);
        assert_eq!(packed(Request::Selected), [[1, 0x81, 2, 0]]);
        assert_eq!(
            packed(Request::Write(Write::Direct(true))),
            [[0, 0, 3, 0x2080], [0, 1, 2, 1]]
        );
        let light = Write::Light {
            index: 2,
            rgb: [0x11, 0x22, 0x33],
        };
        assert_eq!(
            packed(Request::Write(light)),
            [[0, 0, 3, 0x0681], [0, 3, 5, 0x2233_1103]]
        );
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
