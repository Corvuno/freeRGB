//! Glue between the hardware scan, the engine and the module setup service.
//!
//! The scan hands every enumerated HID interface to the setup manager (which
//! decides what becomes a card) and starts a [`ModuleDevice`] for each
//! configured device whose installed module verifies. Nothing here needs the
//! network: installed modules work offline.
use crate::{lock, SharedEngine};
use freergb_device_api::{DeviceError, DeviceId, DeviceStatus, HidTransport};
use freergb_hid::{HidError, HidInterfaceInfo, HidapiTransport, SiblingRule};
use freergb_module_api::InterfaceInfo;
use freergb_modules::host::{Launch, ModuleDevice, Opener};
use freergb_modules::setup::{device_key, Manager, Runtime, Seen};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub fn interface(info: &HidInterfaceInfo) -> InterfaceInfo {
    InterfaceInfo {
        vid: info.vid,
        pid: info.pid,
        interface: info.interface,
        usage_page: info.usage_page,
        usage: info.usage,
        product: info.product.clone(),
    }
}

/// One mouse that shows up as a different USB device per connection:
/// module, vendor, receiver, cable. The cable device exists only while plugged in.
const TWO_WAY: &[(&str, u16, u16, u16)] = &[("logitech", 0x046D, 0xC547, 0xC095)];

/// Both connections share one engine id, so the mouse is listed once and keeps
/// its place in the layout. `None` for ordinary devices.
fn two_way_id(module: &str, vid: u16, pid: u16) -> Option<DeviceId> {
    TWO_WAY
        .iter()
        .find(|t| t.0 == module && t.1 == vid && (t.2 == pid || t.3 == pid))
        .map(|t| DeviceId(format!("module:{module}:{vid:04x}:{:04x}:both", t.2)))
}

/// Setup keys of receivers that give way to a configured cable connection.
fn replaced_by_cable(
    configured: &BTreeMap<String, String>,
    present: &[InterfaceInfo],
) -> BTreeSet<String> {
    let plugged = |module: &str, vid: u16, pid: u16| {
        present.iter().any(|i| {
            i.vid == vid
                && i.pid == pid
                && configured.get(&device_key(i)).is_some_and(|m| m == module)
        })
    };
    present
        .iter()
        .filter(|i| {
            TWO_WAY
                .iter()
                .any(|t| (i.vid, i.pid) == (t.1, t.2) && plugged(t.0, t.1, t.3))
        })
        .map(device_key)
        .collect()
}

/// With two receivers plugged in it is unknown which one the mouse uses, so
/// each connection then stays a device of its own.
fn one_receiver(present: &[InterfaceInfo]) -> bool {
    TWO_WAY.iter().all(|t| {
        let receivers = present
            .iter()
            .filter(|i| (i.vid, i.pid) == (t.1, t.2) && (i.usage_page, i.usage) == (0xFF00, 2));
        receivers.count() <= 1
    })
}

/// Stable engine id without exposing the OS path or serial number.
fn engine_id(module: &str, info: &HidInterfaceInfo, merge: bool) -> DeviceId {
    if let Some(id) = two_way_id(module, info.vid, info.pid).filter(|_| merge) {
        return id;
    }
    let hash = info.path.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    DeviceId(format!(
        "module:{module}:{:04x}:{:04x}:{:08x}",
        info.vid, info.pid, hash as u32
    ))
}

/// Module devices currently in the engine, keyed by setup device key.
fn runtime(engine: &SharedEngine) -> BTreeMap<String, Runtime> {
    let mut out = BTreeMap::new();
    for device in lock(engine).devices() {
        // Keys are remembered when `attach` creates the device.
        let Some(key) = KEYS.with_key(&device.info.id.0) else {
            continue;
        };
        out.insert(
            key,
            Runtime {
                engine_id: device.info.id.0.clone(),
                connected: device.status == DeviceStatus::Connected,
                error: match &device.status {
                    DeviceStatus::Faulted(e) => Some(e.clone()),
                    _ => device.last_error.clone(),
                },
            },
        );
    }
    out
}

/// engine id -> device key, for devices created by [`attach`].
struct Keys(std::sync::Mutex<BTreeMap<String, String>>);

impl Keys {
    fn with_key(&self, id: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }
    fn insert(&self, id: String, key: String) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, key);
    }
    fn ids_for(&self, select: impl Fn(&str) -> bool) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(id, key)| select(key) || select(id))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

static KEYS: Keys = Keys(std::sync::Mutex::new(BTreeMap::new()));

/// Logitech Lightspeed receivers and the Powerplay mat's receiver. The Linux
/// kernel creates a HID device for every mouse behind them, so offering the
/// receiver too would drive one mouse twice.
fn kernel_presents_devices(info: &HidInterfaceInfo) -> bool {
    info.vid == 0x046D && matches!(info.pid, 0xC539 | 0xC53A)
}

/// Called by every hardware scan. `builtin` names interfaces a built-in
/// adapter handles; `allow_start` is false while other RGB software runs.
pub fn scan(
    engine: &SharedEngine,
    list: &[HidInterfaceInfo],
    builtin: &BTreeMap<String, String>,
    allow_start: bool,
) {
    let Some(manager) = lock(engine).modules.clone() else {
        return;
    };
    let list: Vec<HidInterfaceInfo> = list
        .iter()
        .filter(|i| !(cfg!(target_os = "linux") && kernel_presents_devices(i)))
        .cloned()
        .collect();
    let list = list.as_slice();
    let seen: Vec<Seen> = list
        .iter()
        .map(|info| Seen {
            interface: interface(info),
            manufacturer: info.manufacturer.clone(),
            builtin: builtin.get(&info.path).cloned(),
        })
        .collect();
    if allow_start {
        attach(engine, &manager, list, builtin);
    }
    let mut runtime = runtime(engine);
    // The setup card of the receiver shows the state of the mouse on the cable.
    let present: Vec<InterfaceInfo> = seen.iter().map(|s| s.interface.clone()).collect();
    for key in replaced_by_cable(&manager.configured(), &present) {
        let shared = present
            .iter()
            .find(|i| device_key(i) == key)
            .and_then(|i| {
                let module = TWO_WAY.iter().find(|t| (t.1, t.2) == (i.vid, i.pid))?.0;
                two_way_id(module, i.vid, i.pid)
            })
            .and_then(|id| runtime.values().find(|r| r.engine_id == id.0).cloned());
        if let Some(shared) = shared {
            runtime.insert(key, shared);
        }
    }
    manager.observe(&seen, &runtime);
}

fn attach(
    engine: &SharedEngine,
    manager: &Arc<Manager>,
    list: &[HidInterfaceInfo],
    builtin: &BTreeMap<String, String>,
) {
    let configured = manager.configured();
    if configured.is_empty() {
        return;
    }
    let present: Vec<InterfaceInfo> = list.iter().map(interface).collect();
    let merge = one_receiver(&present);
    let replaced = if merge {
        replaced_by_cable(&configured, &present)
    } else {
        BTreeSet::new()
    };
    // The connection in use stays, even if the mouse offers a second interface.
    let usable = |key: &str| {
        configured.contains_key(key)
            && !replaced.contains(key)
            && present.iter().any(|i| device_key(i) == key)
    };
    for info in list.iter().filter(|i| !builtin.contains_key(&i.path)) {
        let interface = interface(info);
        let key = device_key(&interface);
        if replaced.contains(&key) {
            continue;
        }
        let Some(module) = configured.get(&key) else {
            continue;
        };
        let id = engine_id(module, info, merge);
        if crate::mainboard_rgb::device_key(&id.0).is_some() {
            let e = lock(engine);
            if !e.mainboard_rgb.settings().enabled || !e.mainboard_rgb.vendor_software().is_empty()
            {
                continue;
            }
        }
        if lock(engine).has_device(&id) {
            let two_way = two_way_id(module, info.vid, info.pid).as_ref() == Some(&id);
            if !two_way || KEYS.with_key(&id.0).is_some_and(|used| usable(&used)) {
                continue;
            }
            tracing::info!(device = %id, "connection changed");
            lock(engine).remove_devices(|d| *d == id);
        }
        let verified = match manager.store().verified(module) {
            Ok(v) => v,
            Err(error) => {
                tracing::warn!(%module, %error, "module not started");
                continue;
            }
        };
        if !verified
            .manifest
            .devices
            .iter()
            .any(|d| d.matches(&interface))
        {
            continue;
        }
        let name = verified
            .manifest
            .devices
            .iter()
            .find(|d| d.matches(&interface))
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let launch = Launch {
            module_id: module.clone(),
            executable: verified.executable,
            directory: verified.directory,
        };
        let companions = verified
            .manifest
            .companions
            .as_ref()
            .map(|policy| policy.for_device(&interface));
        let path = info.clone();
        let exact = companions.is_some();
        // The daemon owns the handle; the module only receives report bytes.
        let open: Opener = Box::new(move || {
            opened(if exact {
                HidapiTransport::open_exact(&path)
            } else {
                HidapiTransport::open(&path)
            })
        });
        KEYS.insert(id.0.clone(), key.clone());
        tracing::info!(device = %id, %module, "starting module device");
        let mut device = ModuleDevice::new(id, name, launch, interface, open);
        device.set_probe_policy(verified.manifest.probe);
        if let Some(companions) = companions {
            let reserved: BTreeSet<String> = builtin.keys().cloned().collect();
            device.set_companions(
                companions
                    .into_iter()
                    .map(|c| {
                        let open = companion(info.clone(), &c, reserved.clone(), manager.clone());
                        (c.port, open)
                    })
                    .collect(),
            );
        }
        lock(engine).add_scanned(Box::new(device));
    }
}

fn opened(result: Result<HidapiTransport, HidError>) -> Result<Box<dyn HidTransport>, DeviceError> {
    result
        .map(|t| Box::new(t) as Box<dyn HidTransport>)
        .map_err(|e| {
            let message = e.to_string();
            let lower = message.to_lowercase();
            if lower.contains("access") || lower.contains("denied") || lower.contains("permission")
            {
                DeviceError::Refused(format!("Permission: cannot open the device ({message})"))
            } else {
                DeviceError::Refused(format!("Busy or unavailable: {message}"))
            }
        })
}

/// Opens a permitted further interface of the device `main` belongs to. It is
/// looked up again on every (re)connect, because device paths can change.
fn companion(
    main: HidInterfaceInfo,
    rule: &freergb_module_api::companion::Interface,
    builtin: BTreeSet<String>,
    manager: Arc<Manager>,
) -> Opener {
    let rule = SiblingRule {
        interface: rule.interface,
        usage_page: rule.usage_page,
        usage: rule.usage,
    };
    Box::new(move || {
        opened(freergb_hid::sibling(&main, rule).and_then(|found| {
            // Another driver may own that interface; it keeps it.
            if builtin.contains(&found.path)
                || manager
                    .configured()
                    .contains_key(&device_key(&interface(&found)))
            {
                return Err(HidError::Sibling("already used by another driver".into()));
            }
            HidapiTransport::open_exact(&found)
        }))
    })
}

/// Stops module devices for a setup key (retry) or a module (rollback).
pub fn stop(engine: &SharedEngine, select: impl Fn(&str) -> bool) -> usize {
    let ids = KEYS.ids_for(|s| select(s));
    lock(engine).remove_devices(|id| ids.contains(&id.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, interface: i32) -> InterfaceInfo {
        InterfaceInfo {
            vid: 0x046D,
            pid,
            interface,
            usage_page: 0xFF00,
            usage: 2,
            product: None,
        }
    }

    #[test]
    fn a_mouse_on_the_cable_replaces_its_receiver() {
        const MODULE: &str = "logitech";
        let (receiver, cable) = (hid(0xC547, 2), hid(0xC095, 1));
        let both = [receiver.clone(), cable.clone()];
        let setup = |list: &[&InterfaceInfo], module: &str| -> BTreeMap<String, String> {
            list.iter()
                .map(|i| (device_key(i), module.to_owned()))
                .collect()
        };
        let configured = setup(&[&receiver, &cable], MODULE);
        assert_eq!(
            replaced_by_cable(&configured, &both),
            BTreeSet::from([device_key(&receiver)])
        );
        // Unplugged, never set up, or another module: the receiver stays.
        assert!(replaced_by_cable(&configured, &both[..1]).is_empty());
        assert!(replaced_by_cable(&setup(&[&receiver], MODULE), &both).is_empty());
        assert!(replaced_by_cable(&setup(&[&receiver, &cable], "other"), &both).is_empty());

        let id = two_way_id(MODULE, 0x046D, 0xC547);
        assert!(id.is_some());
        assert_eq!(id, two_way_id(MODULE, 0x046D, 0xC095));
        assert_eq!(two_way_id("other", 0x046D, 0xC547), None);
        assert_eq!(two_way_id(MODULE, 0x046D, 0xC548), None);
        assert!(one_receiver(&both));
        assert!(!one_receiver(&[receiver.clone(), receiver, cable]));
    }

    #[test]
    fn only_the_receivers_are_left_to_the_kernel() {
        let info = |pid| HidInterfaceInfo {
            vid: 0x046D,
            pid,
            interface: 2,
            usage_page: 0xFF00,
            usage: 1,
            manufacturer: None,
            product: None,
            serial: None,
            path: String::new(),
        };
        assert!(kernel_presents_devices(&info(0xC539)));
        assert!(kernel_presents_devices(&info(0xC53A)));
        assert!(!kernel_presents_devices(&info(0xC08B)));
        assert!(!kernel_presents_devices(&info(0x407F)));
    }
}
