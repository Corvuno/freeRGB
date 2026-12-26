use super::Key;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F1,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    PeekMessageW, GW_HWNDNEXT, GW_OWNER, MSG, PM_REMOVE, WM_HOTKEY,
};

pub fn support() -> Result<(), String> {
    Ok(())
}

pub fn shortcut_support() -> Result<(), String> {
    Ok(())
}

pub fn rest(_: bool) {}

#[allow(unsafe_code)]
pub fn uptime() -> Duration {
    // SAFETY: takes no arguments and only returns a counter.
    Duration::from_millis(unsafe {
        windows_sys::Win32::System::SystemInformation::GetTickCount64()
    })
}

#[allow(unsafe_code)]
pub fn release_startup_memory() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: the pseudo handle of this process is always valid; both sizes at
    // their maximum are the documented request to empty the working set.
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

pub fn foreground() -> Option<String> {
    let window = active_win_pos_rs::get_active_window().ok()?;
    Some(window.process_path.file_name()?.to_str()?.to_owned())
}

/// Programs that own a visible window with a title, each file name once.
#[allow(unsafe_code)]
pub fn windows() -> Vec<String> {
    let mut pids = BTreeSet::new();
    // SAFETY: a null window asks for the topmost window; only handles return.
    let mut window = unsafe { GetTopWindow(std::ptr::null_mut()) };
    // Windows may be reordered while this walks along them, so it has a limit.
    for _ in 0..10_000 {
        if window.is_null() {
            break;
        }
        // SAFETY: these calls only read; a handle that became invalid in the
        // meantime makes them return zero or null.
        let shown = unsafe {
            IsWindowVisible(window) != 0
                && GetWindowTextLengthW(window) > 0
                && GetWindow(window, GW_OWNER).is_null()
        };
        if shown {
            let mut pid = 0;
            // SAFETY: `pid` is writable for the whole call.
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            pids.insert(pid);
        }
        // SAFETY: as above.
        window = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    let names: BTreeSet<String> = pids.into_iter().filter_map(process_name).collect();
    names.into_iter().collect()
}

#[allow(unsafe_code)]
fn process_name(pid: u32) -> Option<String> {
    // SAFETY: opens a handle for reading the name only.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: `length` holds the size of the writable buffer, and the handle
    // opened above is closed exactly once.
    let ok = unsafe {
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
        CloseHandle(process);
        ok
    };
    if ok == 0 {
        return None;
    }
    let path = String::from_utf16(path.get(..length as usize)?).ok()?;
    path.rsplit('\\').next().map(str::to_owned)
}

/// Hot keys belong to the registering thread and arrive in its message queue,
/// so one thread registers, reads and releases them.
pub struct Registration {
    events: mpsc::Receiver<usize>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Registration {
    pub fn new(keys: &[Key]) -> Result<Self, String> {
        let keys = keys.to_vec();
        let (event_tx, events) = mpsc::sync_channel(64);
        let (ready_tx, ready) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("global-shortcuts".into())
            .spawn(move || run(&keys, &stopped, &ready_tx, &event_tx))
            .map_err(|e| e.to_string())?;
        let registration = Self {
            events,
            stop,
            thread: Some(thread),
        };
        ready.recv().map_err(|e| e.to_string())??;
        Ok(registration)
    }
    pub fn pressed(&mut self) -> Vec<usize> {
        self.events.try_iter().take(64).collect()
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(unsafe_code)]
fn run(
    keys: &[Key],
    stop: &AtomicBool,
    ready: &mpsc::SyncSender<Result<(), String>>,
    events: &mpsc::SyncSender<usize>,
) {
    let mut registered = 0;
    let mut result = Ok(());
    for (id, key) in keys.iter().enumerate() {
        let mut modifiers = MOD_CONTROL | MOD_NOREPEAT;
        if key.alt {
            modifiers |= MOD_ALT;
        }
        if key.shift {
            modifiers |= MOD_SHIFT;
        }
        let code = u32::from(VK_F1) + u32::from(key.function - 1);
        // SAFETY: a null window binds the hot key to this thread; no pointers
        // are retained.
        if unsafe { RegisterHotKey(std::ptr::null_mut(), id as i32, modifiers, code) } == 0 {
            result = Err(format!(
                "Shortcut with F{} is already used by another program",
                key.function
            ));
            break;
        }
        registered += 1;
    }
    let ok = result.is_ok();
    let _ = ready.send(result);
    while ok && !stop.load(Ordering::SeqCst) {
        // SAFETY: MSG is plain data, filled by PeekMessageW.
        let mut message: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: `message` is a valid, writable MSG for the whole call.
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_HOTKEY {
                let _ = events.try_send(message.wParam);
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    for id in 0..registered {
        // SAFETY: releases only ids this thread registered above.
        unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
    }
}
