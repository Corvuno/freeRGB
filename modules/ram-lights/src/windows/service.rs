// SPDX-License-Identifier: GPL-2.0-or-later
//! The Windows service. It needs administrator rights for PawnIO, freeRGB
//! does not get them; freeRGB can only say what `protocol` understands.
//!
//! The bus is untouched until freeRGB connects, and is let go when it leaves.
//! freeRGB starts the service when it needs it, and the service stops by itself
//! soon after freeRGB has left, so nothing keeps running.

use super::{lighting_programs, wide, Access, PawnBus};
use crate::bus::Limits;
use crate::lights::{Fault, Lights, Stop};
use crate::protocol::{parse, Ask, MAX_LINE};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::core::{w, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_PIPE_CONNECTED, ERROR_SERVICE_DOES_NOT_EXIST, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
    OpenSCManagerW, OpenServiceW, QueryServiceStatus, RegisterServiceCtrlHandlerW,
    SetServiceObjectSecurity, SetServiceStatus, StartServiceCtrlDispatcherW, StartServiceW,
    SC_HANDLE, SC_MANAGER_ALL_ACCESS, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_ALL_ACCESS, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_DEMAND_START,
    SERVICE_ERROR_NORMAL, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};

const NAME: PCWSTR = w!("FreeRgbRam");
const PIPE: PCWSTR = w!(r"\\.\pipe\freergb-ram-1");
/// How often to look for other lighting programs while the lights are on.
const LOOK_AROUND: Duration = Duration::from_secs(2);
/// Stops this long after freeRGB left. Longer than freeRGB's pauses between
/// two looks, so it is not started again and again.
const IDLE: Duration = Duration::from_secs(90);
/// The service's own argument that lets it separate sticks.
pub const GIVE_ADDRESSES: &str = "--give-addresses";

/// The sticks while freeRGB is connected. Shared with the stop request.
static LIGHTS: Mutex<Option<Lights<PawnBus>>> = Mutex::new(None);
/// The first error, kept until the service ends.
static STOP: Mutex<Stop> = Mutex::new(Stop::new());
static STATUS: OnceLock<usize> = OnceLock::new();
/// Since when nobody is connected; `None` while freeRGB is.
static ALONE: Mutex<Option<Instant>> = Mutex::new(None);

fn alone() -> std::sync::MutexGuard<'static, Option<Instant>> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends the service once freeRGB has been gone for a while.
fn stop_when_idle() {
    *alone() = Some(Instant::now());
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(5));
        let alone = alone();
        if alone.is_some_and(|since| since.elapsed() >= IDLE) {
            log("stopped, freeRGB is not running");
            report(SERVICE_STOPPED);
            // `alone` is still locked, so no conversation can begin.
            std::process::exit(0);
        }
    });
}

fn lights() -> std::sync::MutexGuard<'static, Option<Lights<PawnBus>>> {
    LIGHTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stop_state() -> std::sync::MutexGuard<'static, Stop> {
    STOP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a short log beside the program, where only administrators can write.
fn log(text: &str) {
    static LINES: Mutex<u32> = Mutex::new(0);
    let mut lines = LINES.lock().unwrap_or_else(PoisonError::into_inner);
    let Ok(path) = std::env::current_exe().map(|exe| exe.with_file_name("log.txt")) else {
        return;
    };
    let first = *lines == 0;
    *lines += 1;
    if *lines > 1000 {
        return;
    }
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let clock = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    );
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!first)
        .truncate(first)
        .open(path);
    if let Ok(mut file) = file {
        let _ = write!(file, "{clock} UTC  {text}\r\n");
    }
}

/// Entry for `--service`: Windows calls `service_main` on its own thread.
pub fn dispatch() -> bool {
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: NAME.cast_mut(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: null_mut(),
            lpServiceProc: None,
        },
    ];
    // SAFETY: the table ends with an empty entry and outlives the call.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) != 0 }
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    // SAFETY: called by Windows once, as RegisterServiceCtrlHandlerW wants.
    let status = unsafe { RegisterServiceCtrlHandlerW(NAME, Some(control)) };
    if status.is_null() {
        return;
    }
    let _ = STATUS.set(status as usize);
    report(SERVICE_RUNNING);
    stop_when_idle();
    serve();
    report(SERVICE_STOPPED);
}

fn report(state: u32) {
    let Some(&handle) = STATUS.get() else {
        return;
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_STOP_PENDING {
            5000
        } else {
            0
        },
    };
    // SAFETY: the handle came from RegisterServiceCtrlHandlerW.
    unsafe { SetServiceStatus(handle as SERVICE_STATUS_HANDLE, &status) };
}

unsafe extern "system" fn control(code: u32) {
    if code == SERVICE_CONTROL_STOP || code == SERVICE_CONTROL_SHUTDOWN {
        report(SERVICE_STOP_PENDING);
        // Waits for the exchange that is under way, so none is cut in half.
        let mut lights = lights();
        leave(&mut lights);
        log("stopped by Windows");
        report(SERVICE_STOPPED);
        std::process::exit(0);
    }
}

/// Hands the sticks back, unless another lighting program has them now.
fn leave(lights: &mut Option<Lights<PawnBus>>) {
    if let Some(mut lights) = lights.take() {
        if lighting_programs().is_ok_and(|names| names.is_empty()) {
            let _ = stop_state().note(lights.release_all());
        }
    }
}

/// Serves one freeRGB after the other. Returns only when Windows refuses the
/// pipe.
pub fn serve() {
    let give = std::env::args().any(|a| a == GIVE_ADDRESSES);
    log(if give {
        "ready, may give sticks their own addresses"
    } else {
        "ready"
    });
    // The system may do everything, users at this PC may talk (read and
    // write, but not add a pipe of the same name), the network nothing.
    let access = Access::new(w!(
        "D:(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019B;;;IU)"
    ));
    // SAFETY: the name is a literal and `access` lives long enough.
    let pipe = unsafe {
        CreateNamedPipeW(
            PIPE,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            1024,
            1024,
            0,
            access.attributes(),
        )
    };
    if pipe == INVALID_HANDLE_VALUE {
        log("the pipe is taken, is the service running twice?");
        return;
    }
    // SAFETY: a fresh handle that nothing else owns.
    let mut pipe = unsafe { File::from_raw_handle(pipe) };
    loop {
        let handle = pipe.as_raw_handle();
        // SAFETY: a valid pipe handle, and no overlapped use.
        let connected = unsafe {
            ConnectNamedPipe(handle, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if connected {
            *alone() = None;
            log("freeRGB connected");
            talk(&mut pipe, give);
            leave(&mut lights());
            *alone() = Some(Instant::now());
            log("freeRGB left");
            // SAFETY: as above. Flushing waits until the last answer was read.
            unsafe { FlushFileBuffers(handle) };
        } else {
            std::thread::sleep(Duration::from_secs(1));
        }
        // SAFETY: as above.
        unsafe { DisconnectNamedPipe(handle) };
    }
}

fn talk(pipe: &mut File, give: bool) {
    let mut looked = Instant::now();
    let mut buffer = Vec::new();
    loop {
        let line = match buffer.iter().position(|&b| b == b'\n') {
            Some(end) => buffer.drain(..=end).collect::<Vec<u8>>(),
            None => {
                let mut part = [0; MAX_LINE];
                match pipe.read(&mut part) {
                    Ok(n) if n > 0 && buffer.len() + n <= 2 * MAX_LINE => {
                        buffer.extend_from_slice(&part[..n]);
                        continue;
                    }
                    _ => return,
                }
            }
        };
        let ask = std::str::from_utf8(&line)
            .ok()
            .and_then(|line| parse(line.trim_end()));
        let hello = ask == Some(Ask::Hello);
        let answer = {
            let mut lights = lights();
            if hello || looked.elapsed() >= LOOK_AROUND {
                looked = Instant::now();
                match lighting_programs() {
                    Ok(names) if names.is_empty() => answer(&mut lights, ask, give),
                    Ok(names) => {
                        if let Some(lights) = lights.as_mut() {
                            lights.abandon();
                        }
                        *lights = None;
                        format!("busy {}", names.join(", "))
                    }
                    Err(why) => format!("stopped {why}"),
                }
            } else {
                answer(&mut lights, ask, give)
            }
        };
        if answer != "ok" {
            log(&answer);
        }
        let last = ["none", "shared", "lost", "busy", "stopped", "refused"]
            .iter()
            .any(|word| answer.starts_with(word));
        let sent = pipe.write_all(format!("{}\n", answer.replace(['\r', '\n'], " ")).as_bytes());
        if last || sent.is_err() {
            return;
        }
    }
}

fn answer(lights: &mut Option<Lights<PawnBus>>, ask: Option<Ask>, give: bool) -> String {
    let now = SystemTime::now();
    let result = match (ask, lights.as_mut()) {
        (Some(Ask::Hello), None) => return hello(lights, give, now),
        (Some(Ask::Alive), Some(lights)) => lights.alive(now),
        (Some(Ask::Release(address)), Some(lights)) => lights.release(address),
        (Some(Ask::Light(address, colours)), Some(lights)) => {
            match lights.light(address, &colours, now) {
                Some(result) => result,
                None => return "refused".into(),
            }
        }
        _ => return "refused".into(),
    };
    match stop_state().note(result) {
        Ok(()) => "ok".into(),
        Err(fault) => describe(&fault),
    }
}

fn hello(lights: &mut Option<Lights<PawnBus>>, give: bool, now: SystemTime) -> String {
    let mut stop = stop_state();
    if let Err(fault) = stop.check() {
        return describe(&fault);
    }
    let limits = if give {
        Limits::LightsAndAddresses
    } else {
        Limits::Lights
    };
    let opened = PawnBus::open(limits)
        .map_err(Fault::Stopped)
        // Not before: without PawnIO there was no traffic to stop.
        .and_then(|bus| stop.note(Lights::open(bus, give, now)));
    match opened {
        Ok(found) => {
            let sticks: Vec<String> = found
                .sticks()
                .map(|(address, leds)| format!("{address:02x}:{leds}"))
                .collect();
            if sticks.is_empty() {
                return if found.shared { "shared" } else { "none" }.into();
            }
            *lights = Some(found);
            format!("sticks {}", sticks.join(" "))
        }
        Err(fault) => describe(&fault),
    }
}

fn describe(fault: &Fault) -> String {
    match fault {
        Fault::Lost => "lost".into(),
        Fault::Stopped(why) => format!("stopped {why}"),
    }
}

// Installing and removing.

struct Service(SC_HANDLE);
impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: closed once; null is refused harmlessly.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn failed(what: &str) -> String {
    format!("{what} ({})", std::io::Error::last_os_error())
}

fn manager() -> Result<Service, String> {
    // SAFETY: null means this PC and its normal service list.
    let handle = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_ALL_ACCESS) };
    if handle.is_null() {
        return Err(failed("Windows' list of services did not open"));
    }
    Ok(Service(handle))
}

/// The service if it is installed.
fn existing(manager: &Service) -> Result<Option<Service>, String> {
    // SAFETY: a valid manager handle and a literal name.
    let handle = unsafe { OpenServiceW(manager.0, NAME, SERVICE_ALL_ACCESS) };
    if !handle.is_null() {
        return Ok(Some(Service(handle)));
    }
    // SAFETY: no preconditions.
    if unsafe { GetLastError() } == ERROR_SERVICE_DOES_NOT_EXIST {
        Ok(None)
    } else {
        Err(failed("the RAM service did not open"))
    }
}

fn stop(service: &Service) -> Result<(), String> {
    // SAFETY: plain data, filled in by Windows.
    let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: a valid service handle; fails harmlessly when it is not running.
    unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) };
    for _ in 0..100 {
        // SAFETY: as above.
        let known = unsafe { QueryServiceStatus(service.0, &mut status) } != 0;
        if known && status.dwCurrentState == SERVICE_STOPPED {
            // The process ends right after reporting this.
            std::thread::sleep(Duration::from_millis(300));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the RAM service did not stop".into())
}

/// Only administrators can change files there, and the service runs with
/// full rights, so it never runs from the folder it was unpacked in.
fn home() -> Result<PathBuf, String> {
    super::pawnio::program_files()
        .map(|files| files.join("freeRGB RAM"))
        .ok_or_else(|| "Program Files was not found".into())
}

pub fn install(give_addresses: bool) -> Result<(), String> {
    let manager = manager()?;
    let old = existing(&manager)?;
    if let Some(service) = &old {
        stop(service)?;
    }
    let home = home()?;
    let exe = home.join("ram-service.exe");
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    if source != exe {
        std::fs::create_dir_all(&home)
            .and_then(|()| std::fs::copy(&source, &exe).map(|_| ()))
            .map_err(|e| format!("copying to {} failed ({e})", home.display()))?;
    }
    let mut command = format!("\"{}\" --service", exe.display());
    if give_addresses {
        command = format!("{command} {GIVE_ADDRESSES}");
    }
    let command = wide(Path::new(&command));
    let title = w!("freeRGB RAM lighting");
    let service = match old {
        Some(service) => {
            // SAFETY: valid handle, strings end in a zero, null keeps a setting.
            let done = unsafe {
                ChangeServiceConfigW(
                    service.0,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_DEMAND_START,
                    SERVICE_ERROR_NORMAL,
                    command.as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                    title,
                )
            };
            if done == 0 {
                return Err(failed("the RAM service was not updated"));
            }
            service
        }
        None => {
            // SAFETY: as above; no account means the local system.
            let handle = unsafe {
                CreateServiceW(
                    manager.0,
                    NAME,
                    title,
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_DEMAND_START,
                    SERVICE_ERROR_NORMAL,
                    command.as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                )
            };
            if handle.is_null() {
                return Err(failed("the RAM service was not created"));
            }
            Service(handle)
        }
    };
    // Users at this PC may look and start it (LC, LO, RP), not change or stop it.
    let access = Access::new(w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;CCLCSWRPLORC;;;IU)"));
    // SAFETY: valid handle; the descriptor lives as long as `access`.
    if unsafe {
        SetServiceObjectSecurity(service.0, DACL_SECURITY_INFORMATION, access.descriptor())
    } == 0
    {
        return Err(failed("freeRGB was not allowed to start the RAM service"));
    }
    // SAFETY: valid handle, no arguments.
    if unsafe { StartServiceW(service.0, 0, null()) } == 0 {
        return Err(failed("the RAM service did not start"));
    }
    Ok(())
}

pub fn remove() -> Result<(), String> {
    let manager = manager()?;
    if let Some(service) = existing(&manager)? {
        stop(&service)?;
        // SAFETY: valid handle.
        if unsafe { DeleteService(service.0) } == 0 {
            return Err(failed("the RAM service was not removed"));
        }
    }
    let home = home()?;
    for file in ["ram-service.exe", "log.txt"] {
        let _ = std::fs::remove_file(home.join(file));
    }
    let _ = std::fs::remove_dir(home);
    Ok(())
}
