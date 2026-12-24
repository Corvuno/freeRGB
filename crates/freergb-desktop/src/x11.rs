use super::{kwin, Key};
use std::collections::BTreeSet;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, GrabMode, ModMask, Window};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
}

/// Plasma on Wayland answers through KWin.
fn kde_wayland() -> bool {
    wayland() && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| is_kde(&d))
}

fn is_kde(desktops: &str) -> bool {
    desktops.split(':').any(|d| d.eq_ignore_ascii_case("KDE"))
}

pub fn support() -> Result<(), String> {
    if kde_wayland() {
        return kwin::problem();
    }
    shortcut_support()
}

pub fn shortcut_support() -> Result<(), String> {
    session(wayland(), std::env::var_os("DISPLAY").is_some())
}

pub fn rest(now: bool) {
    kwin::rest(now);
}

fn session(wayland: bool, display: bool) -> Result<(), String> {
    if wayland {
        // XWayland would only see X11 windows and keys, which looks broken.
        Err("Wayland does not let applications see the focused window or register global shortcuts.".into())
    } else if !display {
        Err("The service has no X11 display (DISPLAY is not set)".into())
    } else {
        Ok(())
    }
}

fn connect() -> Option<(RustConnection, Window)> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    Some((connection, root))
}

fn property(connection: &RustConnection, window: Window, name: &str) -> Option<u32> {
    properties(connection, window, name, 1)?.first().copied()
}

fn properties(
    connection: &RustConnection,
    window: Window,
    name: &str,
    limit: u32,
) -> Option<Vec<u32>> {
    let atom = connection
        .intern_atom(false, name.as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    let value = connection
        .get_property(false, window, atom, AtomEnum::ANY, 0, limit)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .collect();
    Some(value)
}

fn base_name(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
}

/// Wine and Proton games keep the `.exe` name in the first argument.
fn process_name(pid: u32) -> Option<String> {
    let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let first = command.split(|b| *b == 0).next().unwrap_or_default();
    let first = String::from_utf8_lossy(first);
    if let Some(name) = base_name(&first) {
        if name.to_ascii_lowercase().ends_with(".exe") {
            return Some(name.to_owned());
        }
    }
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(path.file_name()?.to_str()?.to_owned())
}

pub fn foreground() -> Option<String> {
    if kde_wayland() {
        return process_name(kwin::active()?);
    }
    support().ok()?;
    let (connection, root) = connect()?;
    let window = property(&connection, root, "_NET_ACTIVE_WINDOW").filter(|w| *w != 0)?;
    process_name(property(&connection, window, "_NET_WM_PID")?)
}

/// Programs that own a window, each file name once.
pub fn windows() -> Vec<String> {
    if kde_wayland() {
        let names: BTreeSet<String> = kwin::open().into_iter().filter_map(process_name).collect();
        return names.into_iter().collect();
    }
    let list = || {
        support().ok()?;
        let (connection, root) = connect()?;
        let windows = properties(&connection, root, "_NET_CLIENT_LIST", 1024)?;
        let pids: BTreeSet<u32> = windows
            .into_iter()
            .filter_map(|window| property(&connection, window, "_NET_WM_PID"))
            .collect();
        let names: BTreeSet<String> = pids.into_iter().filter_map(process_name).collect();
        Some(names.into_iter().collect())
    };
    list().unwrap_or_default()
}

/// Caps Lock and Num Lock (usually Mod2) must not block a shortcut.
fn lock_masks() -> [ModMask; 4] {
    [
        ModMask::default(),
        ModMask::LOCK,
        ModMask::M2,
        ModMask::LOCK | ModMask::M2,
    ]
}

fn modifiers(key: Key) -> ModMask {
    let mut mask = ModMask::CONTROL;
    if key.alt {
        mask |= ModMask::M1;
    }
    if key.shift {
        mask |= ModMask::SHIFT;
    }
    mask
}

pub struct Registration {
    /// Closing the connection releases every grab.
    connection: RustConnection,
    keys: Vec<(u8, u16)>,
}

impl Registration {
    pub fn new(keys: &[Key]) -> Result<Self, String> {
        shortcut_support()?;
        let (connection, root) = connect().ok_or("Cannot connect to the X11 display")?;
        let setup = connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = connection
            .get_keyboard_mapping(first, last - first + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let per_code = usize::from(mapping.keysyms_per_keycode).max(1);
        let mut registered = Vec::new();
        for key in keys {
            // XK_F1 is 0xffbe; the function keys are consecutive.
            let symbol = 0xffbe + u32::from(key.function - 1);
            let index = mapping
                .keysyms
                .chunks(per_code)
                .position(|symbols| symbols.first() == Some(&symbol))
                .ok_or_else(|| format!("This keyboard has no F{}", key.function))?;
            let code = first + index as u8;
            for lock in lock_masks() {
                connection
                    .grab_key(
                        false,
                        root,
                        modifiers(*key) | lock,
                        code,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )
                    .map_err(|e| e.to_string())?
                    .check()
                    .map_err(|_| {
                        format!(
                            "Shortcut with F{} is already used by another program",
                            key.function
                        )
                    })?;
            }
            registered.push((code, u16::from(modifiers(*key))));
        }
        Ok(Self {
            connection,
            keys: registered,
        })
    }

    pub fn pressed(&mut self) -> Vec<usize> {
        let ignored = u16::from(ModMask::LOCK | ModMask::M2);
        let mut pressed = Vec::new();
        for _ in 0..64 {
            let Ok(Some(event)) = self.connection.poll_for_event() else {
                break;
            };
            if let Event::KeyPress(press) = event {
                // Low byte: keyboard modifiers; higher bits are mouse buttons.
                let state = u16::from(press.state) & 0x00ff & !ignored;
                if let Some(index) = self
                    .keys
                    .iter()
                    .position(|key| *key == (press.detail, state))
                {
                    pressed.push(index);
                }
            }
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wayland_and_missing_display_are_explained() {
        assert!(session(true, true).unwrap_err().contains("Wayland"));
        assert!(session(false, false).unwrap_err().contains("DISPLAY"));
        assert!(session(false, true).is_ok());
        assert!(is_kde("KDE") && is_kde("X-Neon:KDE") && !is_kde("GNOME"));
        assert_eq!(base_name(r"C:\Games\Game.exe"), Some("Game.exe"));
        assert_eq!(base_name("/usr/bin/blender"), Some("blender"));
    }
}
