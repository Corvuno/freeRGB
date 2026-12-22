//! Lets programs written for OpenRGB control freeRGB's devices
//! (docs/OPENRGB_SERVER.md).
//!
//! Off by default (`openrgb-server.json`), loopback only. A device a program
//! colours keeps those colours, as with OpenRGB, until the user chooses an
//! effect or the server is switched off. Lighting only: no fans, no pumps.
use crate::{lock, SharedEngine};
use freergb_core::Rgb;
use freergb_device_api::DeviceKind;
use freergb_openrgb::server::{Change, Host, Server};
use freergb_openrgb::wire::{self, Controller, Matrix, Mode, Zone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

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

struct Running {
    server: Server,
    /// Stops connections of this run from changing anything afterwards.
    stopped: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct OpenRgbServer {
    settings: Settings,
    path: Option<PathBuf>,
    /// Set by the service; tests and `--cooling-service` never listen.
    engine: Option<Weak<Mutex<crate::engine::Engine>>>,
    running: Option<Running>,
    error: Option<String>,
    /// Colours set by programs, by device id.
    colors: BTreeMap<String, Vec<Rgb>>,
}

impl OpenRgbServer {
    pub fn with_file(mut self, path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        if std::fs::File::open(&path)
            .and_then(|f| f.take(64 * 1024).read_to_end(&mut bytes))
            .is_ok()
        {
            match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) if s.version == 1 && s.port != 0 => self.settings = s,
                _ => {
                    tracing::warn!(path = %path.display(), "OpenRGB server settings unreadable; off")
                }
            }
        }
        self.path = Some(path);
        self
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

    /// The port the server is switched on for.
    pub(crate) fn port_in_use(&self) -> Option<u16> {
        self.settings.enabled.then_some(self.settings.port)
    }

    fn start(&mut self, client_port: Option<u16>) {
        self.error = None;
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if !self.settings.enabled || self.running.is_some() {
            return;
        }
        if client_port == Some(self.settings.port) {
            self.error = Some("freeRGB's OpenRGB client uses this port".into());
            return;
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let host = Arc::new(EngineHost {
            engine,
            stopped: stopped.clone(),
        });
        match Server::start(self.settings.port, host) {
            Ok(server) => {
                tracing::info!(address = %server.address(), "OpenRGB server listening");
                self.running = Some(Running { server, stopped });
            }
            Err(error) => {
                tracing::warn!(%error, port = self.settings.port, "OpenRGB server not started");
                self.error = Some(format!(
                    "port {} is not available (is OpenRGB running?): {error}",
                    self.settings.port
                ));
            }
        }
    }

    /// Disconnects every program, frees the port and drops their colours.
    pub fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.stopped.store(true, Ordering::SeqCst);
            drop(running.server);
        }
        self.colors.clear();
    }

    /// Hands every device back to the running effect.
    pub fn release(&mut self) {
        self.colors.clear();
    }

    /// Hands one device back to its effect.
    pub fn release_device(&mut self, id: &str) {
        self.colors.remove(id);
    }

    /// The colours a program set, if they fit the device's LEDs.
    pub(crate) fn colors(&self, id: &str, leds: usize) -> Option<&[Rgb]> {
        self.colors
            .get(id)
            .map(Vec::as_slice)
            .filter(|c| c.len() == leds)
    }

    pub fn view(&self) -> Value {
        json!({
            "settings": self.settings,
            "available": self.engine.is_some(),
            "listening": self.running.is_some(),
            "error": self.error,
            "clients": self.running.as_ref().map_or_else(Vec::new, |r| r.server.clients()),
            "controlled": self.colors.keys().collect::<Vec<_>>(),
        })
    }
}

/// Lets the server listen, now and whenever it is switched on.
pub fn allow(engine: &SharedEngine) {
    let weak = Arc::downgrade(engine);
    let mut engine = lock(engine);
    let client_port = engine.openrgb.port_in_use();
    engine.openrgb_server.engine = Some(weak);
    engine.openrgb_server.start(client_port);
}

/// `openrgb.server.set`: `{enabled, port?}`.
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
        port: params.port.unwrap_or(engine.openrgb_server.settings.port),
    };
    if settings.port == 0 {
        return Err("port must be 1..65535".into());
    }
    let client_port = engine.openrgb.port_in_use();
    if settings.enabled && client_port == Some(settings.port) {
        return Err("freeRGB's OpenRGB client uses this port; choose another one".into());
    }
    let server = &mut engine.openrgb_server;
    if settings != server.settings {
        server.save(&settings)?;
        server.stop();
        server.settings = settings;
    }
    // Also retries after the port was taken.
    server.start(client_port);
    Ok(server.view())
}

struct EngineHost {
    engine: Weak<Mutex<crate::engine::Engine>>,
    stopped: Arc<AtomicBool>,
}

impl Host for EngineHost {
    fn devices(&self) -> Vec<String> {
        let Some(engine) = self.engine.upgrade() else {
            return Vec::new();
        };
        let devices = lock(&engine).lit_devices();
        devices.into_iter().map(|(info, _)| info.id.0).collect()
    }

    fn controller(&self, id: &str) -> Option<Controller> {
        let engine = self.engine.upgrade()?;
        let engine = lock(&engine);
        let (info, layout) = engine
            .lit_devices()
            .into_iter()
            .find(|(info, _)| info.id.0 == id)?;
        let colors = match engine.openrgb_server.colors(id, layout.len()) {
            Some(colors) => colors.to_vec(),
            None => engine.effect_colors(id)?,
        };
        Some(Controller {
            kind: device_type(info.kind),
            name: info.name,
            vendor: info.vendor,
            version: info.firmware.unwrap_or_default(),
            serial: info.serial.unwrap_or_default(),
            location: format!("freeRGB: {id}"),
            active_mode: 0,
            modes: vec![Mode {
                name: "Direct".into(),
                flags: wire::MODE_PER_LED_COLOR,
                color_mode: wire::COLORS_PER_LED,
                raw: Vec::new(),
            }],
            zones: vec![Zone {
                name: "LEDs".into(),
                leds: layout.len() as u32,
                matrix: matrix(&layout),
            }],
            leds: layout.leds.iter().map(|l| l.name.clone()).collect(),
            colors: colors.iter().map(|c| c.to_array()).collect(),
        })
    }

    fn change(&self, id: &str, change: Change) {
        let Some(engine) = self.engine.upgrade() else {
            return;
        };
        let mut engine = lock(&engine);
        // Checked under the lock: nothing arrives after switching off.
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let server = &engine.openrgb_server;
        let Some(mut colors) = engine.effect_colors(id) else {
            return;
        };
        if let Some(set) = server.colors(id, colors.len()) {
            colors.copy_from_slice(set);
        }
        let rgb = |[r, g, b]: [u8; 3]| Rgb { r, g, b };
        match change {
            // Each device is offered as one zone.
            Change::All(new)
            | Change::Zone {
                zone: 0,
                colors: new,
            } if new.len() == colors.len() => {
                colors = new.into_iter().map(rgb).collect();
            }
            Change::Led { index, color } if (index as usize) < colors.len() => {
                colors[index as usize] = rgb(color);
            }
            _ => return,
        }
        engine.openrgb_server.colors.insert(id.to_owned(), colors);
    }
}

/// OpenRGB's documented device type values.
fn device_type(kind: DeviceKind) -> i32 {
    match kind {
        DeviceKind::Memory => 1,
        DeviceKind::FanHub | DeviceKind::Cooler => 3,
        DeviceKind::LightingController => 4,
        DeviceKind::Keyboard => 5,
        DeviceKind::Mouse => 6,
        DeviceKind::Headset => 8,
        DeviceKind::Virtual => 13,
        DeviceKind::Other => 17,
    }
}

/// The LED grid of a two-dimensional device such as a keyboard. None for a
/// strip, a very large grid, or LEDs that share a cell.
fn matrix(layout: &freergb_core::LedLayout) -> Option<Matrix> {
    let (width, height) = (u32::from(layout.width), u32::from(layout.height));
    // The block's length field has 16 bits.
    if height < 2 || u64::from(width) * u64::from(height) > 16_000 {
        return None;
    }
    let mut cells = vec![wire::NO_LED; (width * height) as usize];
    for (index, led) in layout.leds.iter().enumerate() {
        let cell =
            cells.get_mut(usize::from(led.pos.1) * width as usize + usize::from(led.pos.0))?;
        if *cell != wire::NO_LED {
            return None;
        }
        *cell = index as u32;
    }
    Some(Matrix {
        width,
        height,
        cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle_line;
    use crate::engine::Engine;
    use freergb_core::LedLayout;
    use freergb_device_api::VirtualDevice;
    use freergb_effects::EffectSpec;
    use freergb_openrgb::wire::{id, Header, HEADER_LEN};
    use std::io::Write;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    fn engine() -> SharedEngine {
        let mut e = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        e.add_device(Box::new(VirtualDevice::new("Strip", LedLayout::strip(2))));
        let e = Arc::new(Mutex::new(e));
        until(&e, || !lock(&e).lit_devices().is_empty());
        e
    }

    fn until(engine: &SharedEngine, mut ready: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < end, "timed out");
            lock(engine).tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn call(engine: &SharedEngine, method: &str, params: Value) -> Value {
        let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        serde_json::from_str(&handle_line(engine, &line.to_string()).line).unwrap()
    }

    fn free_port() -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.local_addr().unwrap().port()
    }

    fn start(engine: &SharedEngine) -> u16 {
        allow(engine);
        let port = free_port();
        let reply = call(
            engine,
            "openrgb.server.set",
            json!({"enabled":true,"port":port}),
        );
        assert_eq!(reply["result"]["listening"], true, "{reply}");
        port
    }

    fn connect(port: u16) -> TcpStream {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
    }

    fn send(stream: &mut TcpStream, device: u32, packet: u32, data: &[u8]) {
        stream
            .write_all(&wire::packet(device, packet, data))
            .unwrap();
    }

    fn receive(stream: &mut TcpStream) -> (u32, Vec<u8>) {
        let mut head = [0; HEADER_LEN];
        stream.read_exact(&mut head).unwrap();
        let header = Header::parse(&head).unwrap();
        let mut data = vec![0; header.len];
        stream.read_exact(&mut data).unwrap();
        (header.packet, data)
    }

    fn read_controller(stream: &mut TcpStream, index: u32) -> Controller {
        send(stream, index, id::CONTROLLER_DATA, &5u32.to_le_bytes());
        Controller::parse(&receive(stream).1, 5).unwrap()
    }

    fn controlled(engine: &SharedEngine) -> usize {
        lock(engine).openrgb_server.colors.len()
    }

    #[test]
    fn choosing_an_effect_for_one_device_ends_only_its_program_colours() {
        use freergb_core::LedLayout;
        use freergb_device_api::VirtualDevice;
        let black = freergb_effects::EffectSpec::Solid {
            color: Rgb::new(0, 0, 0),
        };
        let mut engine = crate::engine::Engine::new(black.clone(), 30);
        for id in ["a", "b"] {
            engine.add_device(Box::new(VirtualDevice::new(id, LedLayout::strip(1))));
            let colors = vec![Rgb::new(1, 2, 3)];
            let id = format!("virtual:{id}");
            engine.openrgb_server.colors.insert(id, colors);
        }
        let change = serde_json::json!({"id":"virtual:a","effect":black});
        engine
            .set_device_effect(serde_json::from_value(change).unwrap())
            .unwrap();
        assert!(engine.openrgb_server.colors("virtual:a", 1).is_none());
        assert!(engine.openrgb_server.colors("virtual:b", 1).is_some());
        engine.clear_device_effects(None).unwrap();
        assert!(engine.openrgb_server.colors("virtual:b", 1).is_none());
    }

    #[test]
    fn off_by_default_and_does_not_listen_until_allowed() {
        let e = engine();
        let view = call(&e, "openrgb.server.get", Value::Null)["result"].clone();
        assert_eq!(view["settings"]["enabled"], false);
        assert_eq!(view["listening"], false);
        let port = free_port();
        let reply = call(
            &e,
            "openrgb.server.set",
            json!({"enabled":true,"port":port}),
        );
        assert_eq!(reply["result"]["listening"], false, "{reply}");
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        for bad in [
            json!({}),
            json!({"enabled":true,"port":0}),
            json!({"enabled":true,"host":"0.0.0.0"}),
        ] {
            assert_eq!(call(&e, "openrgb.server.set", bad)["error"]["code"], -32602);
        }
    }

    #[test]
    fn colours_stay_until_an_effect_is_chosen() {
        let e = engine();
        let port = start(&e);
        let mut client = connect(port);
        send(&mut client, 0, id::CONTROLLER_COUNT, &[]);
        assert_eq!(receive(&mut client).1, 1u32.to_le_bytes());
        let c = read_controller(&mut client, 0);
        assert_eq!((c.name.as_str(), c.leds.len()), ("Strip", 2));
        assert_eq!(c.unsupported(), None);

        client
            .write_all(&wire::update_leds(0, &[[0, 255, 0], [0, 0, 255]]))
            .unwrap();
        until(&e, || controlled(&e) == 1);
        assert_eq!(
            read_controller(&mut client, 0).colors,
            [[0, 255, 0], [0, 0, 255]]
        );
        // One LED, then a frame of the wrong size and an unknown device.
        send(
            &mut client,
            0,
            id::UPDATE_SINGLE_LED,
            &[1, 0, 0, 0, 9, 8, 7, 0],
        );
        client
            .write_all(&wire::update_leds(0, &[[1, 1, 1]]))
            .unwrap();
        client
            .write_all(&wire::update_leds(7, &[[1, 1, 1]; 2]))
            .unwrap();
        assert_eq!(
            read_controller(&mut client, 0).colors,
            [[0, 255, 0], [9, 8, 7]]
        );
        drop(client);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(controlled(&e), 1);

        let effect = json!({"type":"solid","color":{"r":1,"g":2,"b":3}});
        let effect: EffectSpec = serde_json::from_value(effect).unwrap();
        lock(&e).try_set_effect(effect).unwrap();
        assert_eq!(controlled(&e), 0);
    }

    #[test]
    fn freergb_and_web_requests_are_turned_away() {
        let e = engine();
        let port = start(&e);
        let mut own = connect(port);
        send(&mut own, 0, id::SET_CLIENT_NAME, b"freeRGB\0");
        assert_eq!(own.read(&mut [0; 1]).unwrap_or(0), 0);
        let mut web = connect(port);
        web.write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        assert_eq!(web.read(&mut [0; 1]).unwrap_or(0), 0);
        assert_eq!(controlled(&e), 0);
    }

    #[test]
    fn client_and_server_never_share_a_port() {
        let e = engine();
        let port = start(&e);
        let reply = call(&e, "openrgb.set", json!({"enabled":true,"port":port}));
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        call(&e, "openrgb.server.set", json!({"enabled":false}));
        call(&e, "openrgb.set", json!({"enabled":true,"port":port}));
        let reply = call(&e, "openrgb.server.set", json!({"enabled":true}));
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
    }

    #[test]
    fn a_changed_list_is_announced_and_switching_off_disconnects() {
        let e = engine();
        let port = start(&e);
        let mut client = connect(port);
        send(&mut client, 0, id::PROTOCOL_VERSION, &5u32.to_le_bytes());
        assert_eq!(receive(&mut client).1, 5u32.to_le_bytes());
        std::thread::sleep(Duration::from_millis(100));
        lock(&e).add_device(Box::new(VirtualDevice::new("Second", LedLayout::strip(1))));
        until(&e, || lock(&e).lit_devices().len() == 2);
        assert_eq!(receive(&mut client).0, id::DEVICE_LIST_UPDATED);
        client
            .write_all(&wire::update_leds(0, &[[5, 5, 5]; 2]))
            .unwrap();
        until(&e, || controlled(&e) == 1);
        call(&e, "openrgb.server.set", json!({"enabled":false}));
        assert_eq!(controlled(&e), 0);
        assert_eq!(client.read(&mut [0; 1]).unwrap_or(0), 0);
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok());
    }
}
