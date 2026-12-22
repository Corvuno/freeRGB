//! Devices driven through a running OpenRGB (docs/OPENRGB_CLIENT.md).
//!
//! Off by default (`openrgb.json`). A connection thread keeps one session to
//! the SDK server on this computer. The hardware scan calls [`sync`], which
//! turns OpenRGB's controllers into engine devices and decides which USB
//! devices freeRGB must leave to OpenRGB. Two programs never drive the same
//! device: while that cannot be ruled out, freeRGB opens no hardware itself.
use crate::{lock, SharedEngine};
use freergb_device_api::DeviceId;
use freergb_hid::HidInterfaceInfo;
use freergb_openrgb::link::Handle;
use freergb_openrgb::usb::{identify, Usb};
use freergb_openrgb::{Link, OpenRgbDevice, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Name in the conflict list.
pub const PRODUCT: &str = "OpenRGB";
/// OpenRGB lists devices one after another while it starts. Only a list that
/// stayed the same this long says which devices OpenRGB does not have.
const QUIET: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(2);
const MAX_RETRY: Duration = Duration::from_secs(15);

pub fn is_device(id: &DeviceId) -> bool {
    id.0.starts_with("openrgb:")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    pub enabled: bool,
    pub port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: false,
            port: freergb_openrgb::DEFAULT_PORT,
        }
    }
}

#[derive(Clone)]
struct Session {
    /// Distinguishes sessions: list generations start again in each.
    number: u64,
    version: u32,
    handle: Handle,
    /// `None` while a changed list is being read.
    list: Option<Snapshot>,
}

#[derive(Default)]
struct Shared {
    session: Option<Session>,
    error: Option<String>,
}

struct Connection {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct OpenRgb {
    settings: Settings,
    path: Option<PathBuf>,
    allowed: bool,
    connection: Option<Connection>,
    rescan: Arc<AtomicBool>,
    /// Engine devices by id, with session and list generation.
    attached: BTreeMap<String, (u64, u64)>,
    owned: BTreeSet<(u16, u16)>,
    controllers: Vec<Value>,
    hold: Option<&'static str>,
    /// Session whose list was last found complete and fully identified.
    settled: Option<u64>,
}

fn guard(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

impl OpenRgb {
    pub fn with_file(mut self, path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        if std::fs::File::open(&path)
            .and_then(|f| f.take(64 * 1024).read_to_end(&mut bytes))
            .is_ok()
        {
            match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) if s.version == 1 && s.port != 0 => self.settings = s,
                _ => tracing::warn!(path = %path.display(), "OpenRGB settings unreadable; off"),
            }
        }
        self.path = Some(path);
        self
    }

    /// Hardware access is permitted: connect if switched on.
    pub fn allow(&mut self) {
        self.allowed = true;
        self.start();
    }

    /// The port the client uses, while it is switched on.
    pub(crate) fn port_in_use(&self) -> Option<u16> {
        self.settings.enabled.then_some(self.settings.port)
    }

    pub fn take_rescan(&self) -> bool {
        self.rescan.swap(false, Ordering::SeqCst)
    }

    /// Remembers which USB devices OpenRGB drives; `true` if that changed.
    pub fn set_owned(&mut self, owned: BTreeSet<(u16, u16)>) -> bool {
        let changed = self.owned != owned;
        self.owned = owned;
        changed
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    }

    fn start(&mut self) {
        if !self.allowed || !self.settings.enabled || self.connection.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.settings.port));
        let thread = {
            let (stop, shared, rescan) = (stop.clone(), shared.clone(), self.rescan.clone());
            std::thread::Builder::new()
                .name("openrgb-link".into())
                .spawn(move || keep_connected(address, &stop, &shared, &rescan))
        };
        match thread {
            Ok(thread) => {
                self.connection = Some(Connection {
                    stop,
                    shared,
                    thread: Some(thread),
                });
            }
            Err(error) => tracing::error!(%error, "OpenRGB connection thread"),
        }
    }

    /// Ends the session without waiting for it.
    fn stop(&mut self) -> Option<JoinHandle<()>> {
        self.controllers.clear();
        self.hold = None;
        let mut connection = self.connection.take()?;
        connection.stop.store(true, Ordering::SeqCst);
        connection.thread.take()
    }

    pub fn shutdown(&mut self) {
        if let Some(thread) = self.stop() {
            let _ = thread.join();
        }
    }

    pub fn view(&self) -> Value {
        let (mut state, mut error, mut version) = ("off", None, None);
        if let Some(connection) = &self.connection {
            let shared = guard(&connection.shared);
            error.clone_from(&shared.error);
            version = shared.session.as_ref().map(|s| s.version);
            state = if version.is_some() {
                "connected"
            } else {
                "waiting"
            };
        }
        json!({
            "settings": self.settings,
            "available": self.allowed,
            "state": state,
            "error": error,
            "protocol_version": version,
            "controllers": self.controllers,
            "own_devices_paused": self.hold,
        })
    }
}

/// `openrgb.set`: `{enabled, port?}`.
pub fn set(engine: &SharedEngine, params: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        enabled: bool,
        port: Option<u16>,
    }
    let params: Params = serde_json::from_value(params.clone()).map_err(|e| e.to_string())?;
    let mut engine = lock(engine);
    let settings = Settings {
        version: 1,
        enabled: params.enabled,
        port: params.port.unwrap_or(engine.openrgb.settings.port),
    };
    if settings.port == 0 {
        return Err("port must be 1..65535".into());
    }
    if settings.enabled && engine.openrgb_server.port_in_use() == Some(settings.port) {
        return Err("freeRGB's own OpenRGB server uses this port".into());
    }
    if settings != engine.openrgb.settings {
        engine.openrgb.save(&settings)?;
        // Devices go first: they restore their modes over this connection.
        engine.remove_devices(is_device);
        engine.openrgb.stop();
        engine.openrgb.settings = settings;
        engine.openrgb.start();
        engine.openrgb.rescan.store(true, Ordering::SeqCst);
    }
    Ok(engine.openrgb.view())
}

fn keep_connected(
    address: SocketAddr,
    stop: &AtomicBool,
    shared: &Mutex<Shared>,
    rescan: &AtomicBool,
) {
    static SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let pause = |time: Duration| {
        let end = std::time::Instant::now() + time;
        while std::time::Instant::now() < end && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let mut retry = RETRY;
    while !stop.load(Ordering::SeqCst) {
        match Link::connect(address, stop) {
            Ok(link) => {
                tracing::info!(version = link.version(), "connected to OpenRGB");
                retry = RETRY;
                let number = SESSIONS.fetch_add(1, Ordering::SeqCst);
                let mut announced = None;
                while !stop.load(Ordering::SeqCst) && link.error().is_none() {
                    let list = link.snapshot();
                    let now = list
                        .as_ref()
                        .map(|l| (l.generation, l.since.elapsed() >= QUIET));
                    {
                        let mut shared = guard(shared);
                        shared.error = None;
                        shared.session = Some(Session {
                            number,
                            version: link.version(),
                            handle: link.handle(),
                            list,
                        });
                    }
                    if now.is_some() && now != announced {
                        announced = now;
                        rescan.store(true, Ordering::SeqCst);
                    }
                    pause(Duration::from_millis(100));
                }
                let error = link.error().map(|e| e.to_string());
                if let Some(error) = &error {
                    tracing::warn!(%error, "OpenRGB connection ended");
                }
                let mut shared = guard(shared);
                shared.session = None;
                shared.error = error;
            }
            Err(error) => {
                tracing::debug!(%error, "OpenRGB not connected");
                guard(shared).error = Some(error.to_string());
            }
        }
        if !stop.load(Ordering::SeqCst) {
            rescan.store(true, Ordering::SeqCst);
        }
        pause(retry);
        retry = (retry * 2).min(MAX_RETRY);
    }
}

/// What freeRGB may open itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Share {
    /// Not connected: a running OpenRGB is a conflict like any other program.
    Apart,
    /// Connected, but it is not certain which devices OpenRGB drives.
    Hold,
    /// Everything except these USB devices.
    Except(BTreeSet<(u16, u16)>),
}

impl Share {
    pub fn adjust(&self, conflicts: &mut Vec<&'static str>) {
        match self {
            Self::Apart => {}
            // Also when the process has a name that was not recognised.
            Self::Hold if !conflicts.contains(&PRODUCT) => conflicts.push(PRODUCT),
            Self::Hold => {}
            Self::Except(_) => conflicts.retain(|c| *c != PRODUCT),
        }
    }
    pub fn active(&self) -> bool {
        matches!(self, Self::Except(_))
    }
    pub fn owned(&self) -> BTreeSet<(u16, u16)> {
        match self {
            Self::Except(owned) => owned.clone(),
            _ => BTreeSet::new(),
        }
    }
    pub fn owns(&self, vid: u16, pid: u16) -> bool {
        matches!(self, Self::Except(owned) if owned.contains(&(vid, pid)))
    }
}

/// Matches the engine's OpenRGB devices to the current list. `blocked`: the
/// user paused lighting or another RGB program runs.
pub fn sync(engine: &SharedEngine, hid: &[HidInterfaceInfo], blocked: bool) -> Share {
    let mut e = lock(engine);
    let plugins = e.has_hardware_plugins();
    let session = e
        .openrgb
        .connection
        .as_ref()
        .and_then(|c| guard(&c.shared).session.clone());
    let Some(session) = session else {
        e.remove_devices(is_device);
        e.openrgb.attached.clear();
        e.openrgb.controllers.clear();
        e.openrgb.hold = None;
        return Share::Apart;
    };
    let Some(list) = session.list else {
        if blocked || plugins {
            e.remove_devices(is_device);
        }
        if e.openrgb.settled == Some(session.number) && !plugins {
            // Often nothing changed; if it did, the new list asks for a scan.
            return Share::Except(e.openrgb.owned.clone());
        }
        e.openrgb.hold = Some("OpenRGB is updating its device list");
        return Share::Hold;
    };
    let mark = (session.number, list.generation);
    let wanted = |id: &str| {
        list.entries
            .iter()
            .any(|x| x.id == id && x.controller.unsupported().is_none())
    };
    let keep: BTreeSet<String> = e
        .openrgb
        .attached
        .iter()
        .filter(|(id, m)| !blocked && !plugins && **m == mark && wanted(id))
        .map(|(id, _)| id.clone())
        .collect();
    e.remove_devices(|id| is_device(id) && !keep.contains(&id.0));
    e.openrgb.attached.retain(|id, _| keep.contains(id));

    let paths: Vec<_> = hid.iter().map(|i| (i.path.clone(), i.vid, i.pid)).collect();
    let mut owned = BTreeSet::new();
    let mut unknown = list.unreadable > 0;
    let mut controllers = Vec::new();
    for entry in &list.entries {
        let c = &entry.controller;
        let usb = identify(c, &paths, Path::new("/sys/bus/usb/devices"));
        match usb {
            Usb::Device(vid, pid) => {
                owned.insert((vid, pid));
            }
            Usb::Unknown => unknown = true,
            Usb::NotUsb => {}
        }
        let reason = c.unsupported();
        if reason.is_none() && !blocked && !plugins && !e.has_device(&DeviceId(entry.id.clone())) {
            e.add_device(Box::new(OpenRgbDevice::new(
                entry.clone(),
                list.generation,
                session.handle.clone(),
            )));
            e.openrgb.attached.insert(entry.id.clone(), mark);
        }
        controllers.push(json!({
            "id": entry.id,
            "name": c.name,
            "vendor": c.vendor,
            "leds": c.leds.len(),
            "unsupported": reason,
            "usb": match usb {
                Usb::Device(vid, pid) => Some(format!("{vid:04x}:{pid:04x}")),
                _ => None,
            },
            "usb_unknown": usb == Usb::Unknown,
            // freeRGB has its own driver but leaves the device to OpenRGB.
            "duplicate_of": match usb {
                Usb::Device(vid, pid) => own_driver(hid, vid, pid),
                _ => None,
            },
        }));
    }
    e.openrgb.controllers = controllers;
    e.openrgb.hold = if plugins {
        Some("A hardware plugin is configured")
    } else if unknown {
        Some("OpenRGB has a device whose USB identity is unknown")
    } else if list.since.elapsed() < QUIET {
        Some("Waiting for OpenRGB to finish its device list")
    } else {
        None
    };
    if e.openrgb.hold.is_some() {
        e.openrgb.settled = None;
        Share::Hold
    } else {
        e.openrgb.settled = Some(session.number);
        Share::Except(owned)
    }
}

fn own_driver(hid: &[HidInterfaceInfo], vid: u16, pid: u16) -> Option<String> {
    use freergb_protocols::registry::{match_interface_with, SupportLevel};
    hid.iter()
        .filter(|i| i.vid == vid && i.pid == pid)
        .filter_map(|i| match_interface_with(&[], vid, pid, i.usage_page, i.usage))
        .find(|m| m.level >= SupportLevel::Experimental)
        .map(|m| m.device_name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle_line;
    use crate::engine::Engine;
    use freergb_core::Rgb;
    use freergb_device_api::DeviceStatus;
    use freergb_effects::EffectSpec;
    use freergb_openrgb::sim::{controller, Event, Server};
    use freergb_openrgb::Controller;
    use std::time::Instant;

    fn engine() -> SharedEngine {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        e.openrgb.allow();
        Arc::new(Mutex::new(e))
    }

    fn call(engine: &SharedEngine, method: &str, params: Value) -> Value {
        let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        serde_json::from_str(&handle_line(engine, &line.to_string()).line).unwrap()
    }

    fn switch(engine: &SharedEngine, port: u16, enabled: bool) {
        let reply = call(
            engine,
            "openrgb.set",
            json!({"enabled": enabled, "port": port}),
        );
        assert_eq!(reply["result"]["settings"]["enabled"], enabled, "{reply}");
    }

    fn usb(name: &str, vid: u16, pid: u16) -> Controller {
        Controller {
            location: format!(r"HID: \\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_01#1"),
            ..controller(name, 2)
        }
    }

    /// Scans and renders like the service until `ready`.
    fn until(
        engine: &SharedEngine,
        hid: &[HidInterfaceInfo],
        mut ready: impl FnMut(&Share) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let share = sync(engine, hid, false);
            lock(engine).tick(Instant::now());
            if ready(&share) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out: {}",
                lock(engine).openrgb.view()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn connected(engine: &SharedEngine) -> usize {
        let devices = lock(engine).devices();
        devices
            .iter()
            .filter(|d| is_device(&d.info.id) && d.status == DeviceStatus::Connected)
            .count()
    }

    #[test]
    fn off_by_default_and_never_connects_without_consent() {
        let server = Server::start(5, vec![controller("GPU", 1)]);
        let e = engine();
        assert_eq!(sync(&e, &[], false), Share::Apart);
        assert_eq!(
            call(&e, "openrgb.get", Value::Null)["result"]["state"],
            "off"
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(server.client_names().is_empty());
        for bad in [
            json!({}),
            json!({"enabled":true,"port":0}),
            json!({"enabled":true,"host":"x"}),
        ] {
            assert_eq!(call(&e, "openrgb.set", bad)["error"]["code"], -32602);
        }
        // Started with --no-hardware: may be switched on, stays disconnected.
        let e: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::RED },
            30,
        )));
        switch(&e, server.address().port(), true);
        std::thread::sleep(Duration::from_millis(300));
        assert!(server.client_names().is_empty());
    }

    #[test]
    fn colours_arrive_and_switching_off_restores_the_mode() {
        let server = Server::start(5, vec![controller("GPU", 2)]);
        let e = engine();
        switch(&e, server.address().port(), true);
        until(&e, &[], |_| {
            server.controllers()[0].colors == [[255, 0, 0]; 2]
        });
        assert_eq!(connected(&e), 1);
        switch(&e, server.address().port(), false);
        assert_eq!(connected(&e), 0);
        let end = Instant::now() + Duration::from_secs(5);
        while !matches!(server.events().last(), Some(Event::Mode { name, .. }) if name == "Rainbow")
        {
            assert!(Instant::now() < end, "{:?}", server.events());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_restarted_server_gets_its_devices_back_under_the_same_id() {
        let server = Server::start(5, vec![controller("GPU", 1)]);
        let port = server.address().port();
        let e = engine();
        switch(&e, port, true);
        until(&e, &[], |_| connected(&e) == 1);
        let id = lock(&e).devices()[0].info.id.clone();
        drop(server);
        until(&e, &[], |share| {
            *share == Share::Apart && lock(&e).devices().is_empty()
        });
        let server = Server::start_at(port, 5, vec![controller("New", 1), controller("GPU", 1)]);
        until(&e, &[], |_| server.controllers()[1].colors == [[255, 0, 0]]);
        assert!(lock(&e).has_device(&id));
        assert_eq!(connected(&e), 2);
    }

    #[test]
    fn devices_openrgb_drives_are_left_to_it() {
        // K70 CORE: freeRGB has its own driver for it.
        let k70 = HidInterfaceInfo {
            vid: 0x1b1c,
            pid: 0x1bfd,
            interface: 1,
            usage_page: 0xff42,
            usage: 1,
            manufacturer: None,
            product: None,
            serial: None,
            path: "own-path".into(),
        };
        let hid = [k70];
        let server = Server::start(5, vec![usb("K70", 0x1b1c, 0x1bfd), controller("RAM", 1)]);
        let e = engine();
        switch(&e, server.address().port(), true);
        // Until the list is known to be complete nothing is opened directly.
        until(&e, &hid, |share| *share != Share::Apart);
        assert_eq!(sync(&e, &hid, false), Share::Hold);
        until(&e, &hid, Share::active);
        let share = sync(&e, &hid, false);
        assert!(share.owns(0x1b1c, 0x1bfd) && !share.owns(0x1b1c, 0x0c3f));
        let mut conflicts = vec!["OpenRGB"];
        share.adjust(&mut conflicts);
        assert!(conflicts.is_empty());
        let view = call(&e, "openrgb.get", Value::Null)["result"].clone();
        assert!(view["controllers"][0]["duplicate_of"].is_string(), "{view}");
        assert!(view["controllers"][1]["duplicate_of"].is_null());
        assert!(view["own_devices_paused"].is_null());

        // A controller that cannot be identified pauses own devices again,
        // but still works through OpenRGB.
        let mystery = Controller {
            location: "somewhere".into(),
            ..controller("Mystery", 1)
        };
        server.set_controllers(vec![mystery]);
        until(&e, &hid, |_| {
            server.controllers()[0].colors == [[255, 0, 0]]
        });
        std::thread::sleep(QUIET);
        let share = sync(&e, &hid, false);
        assert_eq!(share, Share::Hold);
        let mut conflicts = vec!["iCUE"];
        share.adjust(&mut conflicts);
        assert_eq!(conflicts, ["iCUE", "OpenRGB"]);
    }

    #[test]
    fn pause_and_other_software_release_openrgb_devices_too() {
        let server = Server::start(5, vec![controller("GPU", 1)]);
        let e = engine();
        switch(&e, server.address().port(), true);
        until(&e, &[], |_| connected(&e) == 1);
        assert_eq!(lock(&e).set_lighting_paused(true), 1);
        sync(&e, &[], true);
        assert_eq!(connected(&e), 0);
        lock(&e).set_lighting_paused(false);
        until(&e, &[], |_| connected(&e) == 1);
        sync(&e, &[], true);
        assert_eq!(connected(&e), 0);
    }

    #[test]
    fn unsuitable_controllers_are_listed_with_a_reason_but_not_driven() {
        let mut fixed = controller("Fixed", 1);
        fixed.modes.pop();
        let server = Server::start(5, vec![fixed]);
        let e = engine();
        switch(&e, server.address().port(), true);
        until(&e, &[], Share::active);
        assert!(lock(&e).devices().is_empty());
        let view = lock(&e).openrgb.view();
        assert!(view["controllers"][0]["unsupported"].is_string());
        assert!(server.events().is_empty());
    }

    #[test]
    fn settings_persist_and_damaged_files_mean_off() {
        let path =
            std::env::temp_dir().join(format!("freergb-openrgb-{}.json", std::process::id()));
        let settings = Settings {
            enabled: true,
            port: 7000,
            ..Default::default()
        };
        let o = OpenRgb::default().with_file(path.clone());
        assert_eq!(o.settings, Settings::default());
        o.save(&settings).unwrap();
        assert_eq!(
            OpenRgb::default().with_file(path.clone()).settings,
            settings
        );
        std::fs::write(&path, "{\"enabled\":true").unwrap();
        assert!(!OpenRgb::default().with_file(path.clone()).settings.enabled);
        std::fs::remove_file(path).unwrap();
    }
}
