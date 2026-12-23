//! LED strips on the network that the user entered (docs/NETWORK_LEDS.md).
//!
//! The list lives in `network.json` and is empty by default. Devices exist only
//! while hardware access is allowed, lighting is not paused and no other RGB
//! program that might drive the same strips runs.
use crate::{lock, SharedEngine};
use freergb_device_api::DeviceId;
use freergb_net::{NetDevice, Target};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

const MAX_TARGETS: usize = 32;

pub fn is_device(id: &DeviceId) -> bool {
    id.0.starts_with("net:")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    version: u32,
    /// Identifies this installation as an E1.31 source.
    cid: [u8; 16],
    devices: Vec<Target>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            cid: new_cid(),
            devices: Vec::new(),
        }
    }
}

/// A random (version 4) UUID from the keys std draws for its hash maps.
fn new_cid() -> [u8; 16] {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let mut cid = [0; 16];
    for half in cid.chunks_mut(8) {
        half.copy_from_slice(&RandomState::new().build_hasher().finish().to_be_bytes());
    }
    cid[6] = cid[6] & 0x0f | 0x40;
    cid[8] = cid[8] & 0x3f | 0x80;
    cid
}

fn check(devices: &[Target]) -> Result<(), String> {
    if devices.len() > MAX_TARGETS {
        return Err(format!("at most {MAX_TARGETS} network devices"));
    }
    for (i, device) in devices.iter().enumerate() {
        device
            .check()
            .map_err(|e| format!("device {}: {e}", i + 1))?;
        if devices[..i].iter().any(|other| other.overlaps(device)) {
            return Err(format!("device {}: same LEDs as an earlier one", i + 1));
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Network {
    settings: Settings,
    path: Option<PathBuf>,
    allowed: bool,
    /// `None` until the first scan has looked for other RGB software.
    blocked: Option<bool>,
}

impl Network {
    pub fn with_file(mut self, path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        if std::fs::File::open(&path)
            .and_then(|f| f.take(64 * 1024).read_to_end(&mut bytes))
            .is_ok()
        {
            match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) if s.version == 1 && check(&s.devices).is_ok() => self.settings = s,
                _ => {
                    tracing::warn!(path = %path.display(), "network device list unreadable; empty")
                }
            }
        }
        self.path = Some(path);
        self
    }

    /// Hardware access is permitted.
    pub fn allow(&mut self) {
        self.allowed = true;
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

    pub fn view(&self) -> Value {
        json!({
            "devices": self.settings.devices,
            "available": self.allowed,
            "blocked": self.blocked == Some(true),
        })
    }
}

/// Adds the listed devices that are missing, or removes all while `blocked`.
pub fn sync(engine: &SharedEngine, blocked: bool) {
    let mut e = lock(engine);
    e.network.blocked = Some(blocked);
    apply(&mut e);
}

fn apply(e: &mut crate::engine::Engine) {
    if !e.network.allowed || e.network.blocked != Some(false) || e.lighting_paused() {
        e.remove_devices(is_device);
        return;
    }
    let cid = e.network.settings.cid;
    for target in e.network.settings.devices.clone() {
        if !e.has_device(&target.id()) {
            e.add_device(Box::new(NetDevice::new(target, cid)));
        }
    }
}

/// `network.set`: `{devices:[...]}` replaces the whole list.
pub fn set(engine: &SharedEngine, params: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        devices: Vec<Target>,
    }
    let params: Params = serde_json::from_value(params.clone()).map_err(|e| e.to_string())?;
    check(&params.devices)?;
    let mut engine = lock(engine);
    if params.devices != engine.network.settings.devices {
        let settings = Settings {
            devices: params.devices,
            ..engine.network.settings.clone()
        };
        engine.network.save(&settings)?;
        engine.remove_devices(is_device);
        engine.network.settings = settings;
        apply(&mut engine);
    }
    Ok(engine.network.view())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle_line;
    use crate::engine::Engine;
    use freergb_core::Rgb;
    use freergb_effects::EffectSpec;
    use std::sync::{Arc, Mutex};

    fn engine() -> SharedEngine {
        Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::RED },
            30,
        )))
    }

    fn call(engine: &SharedEngine, method: &str, params: Value) -> Value {
        let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        serde_json::from_str(&handle_line(engine, &line.to_string()).line).unwrap()
    }

    // Loopback targets: nothing leaves this computer.
    fn strip() -> Value {
        json!({"devices":[{"name":"Desk","address":"127.0.0.1","protocol":"ddp","leds":3}]})
    }

    fn count(engine: &SharedEngine) -> usize {
        lock(engine).devices().len()
    }

    #[test]
    fn devices_need_permission_a_scan_and_no_pause() {
        let e = engine();
        call(&e, "network.set", strip());
        sync(&e, false);
        assert_eq!(count(&e), 0, "started with --no-hardware");

        lock(&e).network.allow();
        sync(&e, true);
        assert_eq!(count(&e), 0);
        sync(&e, false);
        sync(&e, false);
        assert_eq!(count(&e), 1);
        lock(&e).set_lighting_paused(true);
        assert_eq!(count(&e), 0);
        sync(&e, false);
        assert_eq!(count(&e), 0);
        lock(&e).set_lighting_paused(false);
        sync(&e, false);
        assert_eq!(count(&e), 1);
        let reply = call(&e, "network.set", json!({"devices":[]}));
        assert_eq!(reply["result"]["devices"], json!([]));
        assert_eq!(count(&e), 0);
    }

    #[test]
    fn bad_lists_are_rejected_and_leave_the_old_one() {
        let e = engine();
        call(&e, "network.set", strip());
        let device = strip()["devices"][0].clone();
        for bad in [
            json!({"devices":[device, device]}),
            json!({"devices":[{"name":"x","address":"example.com","protocol":"ddp","leds":1}]}),
            json!({"devices":[{"name":"x","address":"8.8.8.8","protocol":"ddp","leds":1}]}),
        ] {
            assert_eq!(call(&e, "network.set", bad)["error"]["code"], -32602);
        }
        let view = call(&e, "network.get", Value::Null);
        assert_eq!(view["result"]["devices"], strip()["devices"]);
    }

    #[test]
    fn list_and_source_id_persist() {
        let path = std::env::temp_dir().join(format!("freergb-net-{}.json", std::process::id()));
        let network = Network::default().with_file(path.clone());
        let mut settings = network.settings.clone();
        settings.devices =
            serde_json::from_value(strip()["devices"].clone()).expect("valid fixture");
        network.save(&settings).unwrap();
        assert_eq!(
            Network::default().with_file(path.clone()).settings,
            settings
        );
        std::fs::write(&path, "{").unwrap();
        let damaged = Network::default().with_file(path.clone());
        assert!(damaged.settings.devices.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
