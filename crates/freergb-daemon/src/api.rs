//! JSON-RPC 2.0 handler, one request per line. Transport-agnostic so it can be
//! tested without sockets. Method reference: `docs/LOCAL_API.md`.

use crate::{lock, SharedEngine};
use freergb_control::channels::ChannelRole;
use freergb_core::Rgb;
use freergb_effects::EffectSpec;
use serde_json::{json, Value};

/// Longest wait for confirmed fan returns; clients give up after 3 s.
const REVOKE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

pub const API_VERSION: u32 = 1;

/// Outcome of one request: the response line and whether the daemon should
/// shut down afterwards.
pub struct Reply {
    pub line: String,
    pub shutdown: bool,
    /// Set after `events.subscribe`: the connection now only carries events.
    pub subscription: Option<crate::events::Subscription>,
}

/// Motherboard channels of both systems, the ones the user can name.
fn board_channels(engine: &crate::engine::Engine) -> Vec<crate::mainboard::Channel> {
    let mut channels = engine.mainboard.channels();
    channels.extend(engine.hwmon.channels());
    channels
}

fn error(id: Value, code: i64, msg: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg.into()}})
}

/// `modules.*`: device setup and hardware modules (docs/HARDWARE_MODULES.md).
/// Long work runs on its own thread; callers poll `modules.status`.
/// Errors: -32006 modules disabled, -32602 bad params, -32005 refused.
fn module_call(
    engine: &SharedEngine,
    method: &str,
    params: &Value,
) -> Result<Value, (i64, String)> {
    if method == "modules.modes" {
        let id = params["device"]
            .as_str()
            .ok_or_else(|| invalid_params("expected device id"))?;
        let command: freergb_module_api::modes::Command =
            serde_json::from_value(params["command"].clone()).map_err(invalid_params)?;
        if matches!(
            command,
            freergb_module_api::modes::Command::Save { confirmed: false }
        ) {
            return Err((-32005, "save requires explicit user confirmation".into()));
        }
        let sender = {
            let engine = lock(engine);
            if !matches!(command, freergb_module_api::modes::Command::List)
                && (engine.lighting_paused() || !engine.conflicts().is_empty())
            {
                return Err((-32005, "hardware control is paused".into()));
            }
            engine
                .hardware_mode_sender(id)
                .ok_or((-32004, "device not found".into()))?
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        sender
            .try_send(crate::engine::ModeWork {
                command: serde_json::to_value(command).map_err(invalid_params)?,
                deadline: std::time::Instant::now() + std::time::Duration::from_secs(1),
                reply: tx,
            })
            .map_err(|_| (-32005, "device control busy or stopped".into()))?;
        return rx
            .recv_timeout(std::time::Duration::from_secs(4))
            .map_err(|_| {
                (
                    -32005,
                    "device control timed out or stopped; inspect state before retry".into(),
                )
            })?
            .map_err(|e| (-32005, e));
    }
    let manager = lock(engine)
        .modules
        .clone()
        .ok_or((-32006, "hardware modules are disabled".to_string()))?;
    let keys = || -> Result<Vec<String>, (i64, String)> {
        serde_json::from_value::<Vec<String>>(params["keys"].clone())
            .map_err(invalid_params)
            .and_then(|k| {
                if k.is_empty() || k.len() > 64 {
                    Err(invalid_params("1..64 keys"))
                } else {
                    Ok(k)
                }
            })
    };
    let spawn = |name: &str, work: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new()
            .name(name.into())
            .spawn(work)
            .map(|_| json!(true))
            .map_err(|e| (-32005, e.to_string()))
    };
    match method {
        "modules.status" => {
            let mut status = json!(manager.status());
            status["light_test_remaining_s"] = json!(lock(engine).light_test_remaining());
            Ok(status)
        }
        "modules.catalog.refresh" => spawn(
            "module-catalog",
            Box::new(move || manager.refresh_catalog()),
        ),
        "modules.setup.start" => {
            let keys = keys()?;
            spawn("module-setup", Box::new(move || manager.run(&keys)))
        }
        "modules.setup.retry" => {
            let keys = keys()?;
            // A device that gave up must start with a fresh module process.
            crate::modules::stop(engine, |k| keys.iter().any(|x| x == k));
            spawn("module-setup", Box::new(move || manager.run(&keys)))
        }
        "modules.setup.cancel" => {
            manager.cancel();
            Ok(json!(true))
        }
        "modules.setup.dismiss" => {
            manager.dismiss(&keys()?);
            Ok(json!(true))
        }
        "modules.setup.complete" => {
            manager.complete_first_run();
            Ok(json!(true))
        }
        "modules.forget" => {
            let keys = keys()?;
            crate::modules::stop(engine, |k| keys.iter().any(|x| x == k));
            for key in &keys {
                manager.forget(key);
            }
            Ok(json!(true))
        }
        "modules.rollback" => {
            let id = params["id"]
                .as_str()
                .ok_or_else(|| invalid_params("expected module id"))?
                .to_owned();
            let version = manager
                .store()
                .rollback(&id)
                .map_err(|e| (-32005, e.to_string()))?;
            let prefix = format!("module:{id}:");
            crate::modules::stop(engine, |k| k.starts_with(&prefix));
            manager
                .rescan
                .store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({ "version": version }))
        }
        "modules.light_test" => {
            let ids: Vec<String> =
                serde_json::from_value(params["devices"].clone()).map_err(invalid_params)?;
            lock(engine)
                .start_light_test(ids)
                .map_err(|e| (-32005, e))
                .map(|()| json!(true))
        }
        _ => Err((-32601, format!("unknown method {method}"))),
    }
}

fn invalid_params(e: impl std::fmt::Display) -> (i64, String) {
    (-32602, format!("invalid params: {e}"))
}

/// `frames.push`: colours from another program, shown until they expire.
fn push_frame(engine: &SharedEngine, params: &Value) -> Result<Value, (i64, String)> {
    use crate::external::Push;

    match crate::external::parse(params).map_err(invalid_params)? {
        Push::Canvas { canvas, hold } => {
            lock(engine)
                .external
                .set_canvas(canvas, std::time::Instant::now() + hold);
        }
        Push::Device { id, pixels, hold } => {
            let mut engine = lock(engine);
            let layout = engine
                .device_layout(&id)
                .ok_or((-32004, "device not found".to_owned()))?;
            let frame =
                crate::external::device_frame(&pixels, layout.len()).map_err(invalid_params)?;
            engine
                .external
                .set_device(id, frame, std::time::Instant::now() + hold);
        }
    }
    Ok(json!(true))
}

/// `custom_effects.*`: the effect editor's library (same storage rules as profiles).
fn custom_effect_call(
    engine: &SharedEngine,
    method: &str,
    params: &Value,
) -> Result<Value, (i64, String)> {
    use crate::profiles::ProfileError;

    let dir = lock(engine).custom_effects_dir().ok_or((
        -32003,
        "custom effects are disabled (daemon runs with --no-state)".to_owned(),
    ))?;
    let map_err = |e: ProfileError| match e {
        ProfileError::InvalidName(_) | ProfileError::Corrupt(..) => (-32602, e.to_string()),
        ProfileError::NotFound(_) => (-32004, e.to_string()),
        ProfileError::Io(_) => (-32000, e.to_string()),
    };
    let name = || {
        params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("expected {\"name\": \"…\"}"))
    };
    match method {
        "custom_effects.list" => crate::custom_effects::list(&dir)
            .map(|l| json!(l))
            .map_err(map_err),
        "custom_effects.get" => crate::custom_effects::load(&dir, name()?)
            .map(|s| json!(s))
            .map_err(map_err),
        "custom_effects.save" => {
            let n = name()?;
            let spec: EffectSpec =
                serde_json::from_value(params.get("effect").cloned().unwrap_or(Value::Null))
                    .map_err(invalid_params)?;
            crate::custom_effects::save(&dir, n, &spec)
                .map(|()| json!(true))
                .map_err(map_err)
        }
        _ => crate::custom_effects::delete(&dir, name()?)
            .map(|()| json!(true))
            .map_err(map_err),
    }
}

/// The `userConfig.json` of FanControl, as text or as an object.
fn fancontrol_document(params: &Value) -> Result<String, (i64, String)> {
    match &params["document"] {
        Value::String(text) => Ok(text.clone()),
        Value::Null => Err(invalid_params("document required")),
        document => Ok(document.to_string()),
    }
}

/// `profiles.*` methods. Errors: -32602 bad name, -32004 not found,
/// -32003 profiles disabled (`--no-state`), -32000 I/O.
fn profile_call(
    engine: &SharedEngine,
    method: &str,
    params: &Value,
) -> Result<Value, (i64, String)> {
    use crate::profiles::{self, ProfileError};

    let dir = lock(engine)
        .profiles_dir()
        .map(std::path::Path::to_path_buf)
        .ok_or((
            -32003,
            "profiles are disabled (daemon runs with --no-state)".to_owned(),
        ))?;
    let map_err = |e: ProfileError| match e {
        ProfileError::InvalidName(_) | ProfileError::Corrupt(..) => (-32602, e.to_string()),
        ProfileError::NotFound(_) => (-32004, e.to_string()),
        _ => (-32000, e.to_string()),
    };
    let name = || {
        params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("expected {\"name\": \"…\"}"))
    };

    match method {
        "profiles.list" => profiles::list(&dir).map(|l| json!(l)).map_err(map_err),
        "profiles.save" => {
            let n = name()?;
            let s = lock(engine).current_state();
            profiles::save(&dir, n, &s)
                .map(|()| json!(true))
                .map_err(map_err)
        }
        "profiles.load" => {
            let s = profiles::load(&dir, name()?).map_err(map_err)?;
            let mut engine = lock(engine);
            engine
                .try_set_effect(s.effect.clone())
                .map_err(|e| (-32000, e))?;
            engine.apply_state(s);
            Ok(json!(true))
        }
        _ => profiles::delete(&dir, name()?)
            .map(|()| json!(true))
            .map_err(map_err),
    }
}

/// `device_effects.*`: effects for single devices and zones. Errors: -32602 bad
/// params, -32004 unknown device or zone, -32000 effect or storage failure.
fn device_effect_call(
    engine: &SharedEngine,
    method: &str,
    params: &Value,
) -> Result<Value, (i64, String)> {
    use crate::device_effects::SetError;

    let map_err = |e: SetError| match e {
        SetError::Invalid(m) => invalid_params(m),
        SetError::NotFound(m) => (-32004, m),
        SetError::Failed(m) => (-32000, m),
    };
    match method {
        "device_effects.list" => Ok(json!(lock(engine).device_effects())),
        "device_effects.zones" => {
            let id = params["id"]
                .as_str()
                .ok_or_else(|| invalid_params("expected device id"))?;
            lock(engine)
                .suggested_zones(id)
                .map(|zones| json!(zones))
                .ok_or_else(|| (-32004, format!("no device with id {id:?}")))
        }
        "device_effects.set" => {
            if params.get("effect").is_none() {
                return Err(invalid_params(
                    "effect required (null returns to the effect below)",
                ));
            }
            let change = serde_json::from_value(params.clone()).map_err(invalid_params)?;
            lock(engine)
                .set_device_effect(change)
                .map(|()| json!(true))
                .map_err(map_err)
        }
        "device_effects.clear" => {
            let id = match params.get("id") {
                None => None,
                Some(Value::String(id)) => Some(id.as_str()),
                Some(_) => return Err(invalid_params("id must be a device id")),
            };
            lock(engine)
                .clear_device_effects(id)
                .map(|n| json!({ "cleared": n }))
                .map_err(map_err)
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    }
}

/// `layouts.*` methods: named device placements, independent of effect and
/// brightness. Error codes as for `profiles.*`.
fn layout_call(
    engine: &SharedEngine,
    method: &str,
    params: &Value,
) -> Result<Value, (i64, String)> {
    use crate::layouts::{self, LayoutStoreError};

    let dir = lock(engine).layouts_dir().ok_or((
        -32003,
        "layouts are disabled (daemon runs with --no-state)".to_owned(),
    ))?;
    let map_err = |e: LayoutStoreError| match e {
        LayoutStoreError::InvalidName(_) | LayoutStoreError::Corrupt(..) => (-32602, e.to_string()),
        LayoutStoreError::NotFound(_) => (-32004, e.to_string()),
        _ => (-32000, e.to_string()),
    };
    let name = || {
        params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("expected {\"name\": \"…\"}"))
    };

    match method {
        "layouts.list" => layouts::list(&dir).map(|l| json!(l)).map_err(map_err),
        "layouts.save" => {
            let n = name()?;
            let placement = lock(engine).current_placement();
            layouts::save(&dir, n, &placement)
                .map(|()| json!(true))
                .map_err(map_err)
        }
        "layouts.export" => layouts::load(&dir, name()?)
            .map(|placement| json!(placement.shared()))
            .map_err(map_err),
        "layouts.import" => {
            let n = name()?;
            let placement: layouts::Placement =
                serde_json::from_value(params["layout"].clone()).map_err(invalid_params)?;
            placement.validate().map_err(invalid_params)?;
            layouts::save(&dir, n, &placement)
                .map(|()| json!(true))
                .map_err(map_err)
        }
        "layouts.load" => {
            let placement = layouts::load(&dir, name()?).map_err(map_err)?;
            let mut engine = lock(engine);
            engine.remember_placement(true);
            engine.load_placement(placement);
            Ok(json!(true))
        }
        _ => layouts::delete(&dir, name()?)
            .map(|()| json!(true))
            .map_err(map_err),
    }
}

pub fn handle_line(engine: &SharedEngine, line: &str) -> Reply {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Reply {
                line: error(Value::Null, -32700, format!("parse error: {e}")).to_string(),
                shutdown: false,
                subscription: None,
            }
        }
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return Reply {
            line: error(id, -32600, "missing method").to_string(),
            shutdown: false,
            subscription: None,
        };
    };
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let mut shutdown = false;
    let mut subscription = None;

    let result: Result<Value, (i64, String)> = match method {
        "community.inbox" | "community.thread" | "community.reply" => {
            let manager=lock(engine).marketplace.clone();
            manager.ok_or((-32003,"Community service unavailable".into())).and_then(|manager|manager.inbox(method.strip_prefix("community.").unwrap_or_default(), &params).map_err(|e|(-32000,e)))
        }
        "community.submit" => {
            if params["reviewed"] != true {
                Err((-32602,"Review the report before sending".into()))
            } else {
                let manager=lock(engine).marketplace.clone();
                manager.ok_or((-32003,"Community service unavailable".into())).and_then(|manager| {
                    manager.submit_report(params["kind"].as_str().unwrap_or_default(), &params["payload"], params["request_id"].as_str().unwrap_or_default()).map_err(|e|(-32000,e))
                })
            }
        }
        "marketplace.status" => {
            let engine = lock(engine);
            match &engine.marketplace {
                Some(manager) => Ok(json!({"packages": manager.view(), "active": engine.effect(), "runtime_error": engine.runtime_error(), "runtime_error_code": engine.runtime_error_code()})),
                None => Err((-32003, "Marketplace is unavailable".into())),
            }
        }
        "marketplace.report.prepare" => crate::report::marketplace(&lock(engine), params["kind"].as_str().unwrap_or_default())
            .map_err(|e|(-32602,e)),
        "marketplace.community.set" => {
            let manager = lock(engine).marketplace.clone();
            let flag = |key: &str| match &params[key] {
                Value::Null => Ok(None),
                Value::Bool(v) => Ok(Some(*v)),
                _ => Err((-32602, format!("{key} must be true or false"))),
            };
            match manager {
                Some(manager) => flag("online")
                    .and_then(|online| flag("count_downloads").map(|count| (online, count)))
                    .and_then(|(online, count)| {
                        manager.set_community(online, count).map_err(|e| (-32000, e))
                    })
                    .map(|settings| json!(settings)),
                None => Err((-32003, "Marketplace is unavailable".into())),
            }
        }
        "marketplace.ratings.refresh" | "marketplace.rate" => {
            let manager=lock(engine).marketplace.clone();
            match manager {
                Some(manager)=> {
                    let result=if method=="marketplace.ratings.refresh" {manager.refresh_ratings()}
                    else {
                        let id=params["id"].as_str().unwrap_or_default();
                        let stars=if params["stars"].is_null() {Ok(None)} else {
                            params["stars"].as_u64().filter(|v|(1..=5).contains(v)).map(|v|Some(v as u8)).ok_or("Choose between one and five stars".to_owned())
                        };
                        stars.and_then(|stars|manager.rate(id,stars))
                    };
                    result.map(|()|json!(true)).map_err(|e|(-32000,e))
                }
                None=>Err((-32003,"Marketplace is unavailable".into())),
            }
        }
        "marketplace.refresh" | "marketplace.install" | "marketplace.cancel" => {
            let manager = lock(engine).marketplace.clone();
            match manager {
                Some(manager) => {
                    let result = if method == "marketplace.refresh" { manager.refresh() }
                        else if method == "marketplace.cancel" {manager.cancel_install()}
                        else {
                            let accepted = match &params["permissions"] {
                                Value::Null => Ok(Vec::new()),
                                list => serde_json::from_value::<Vec<String>>(list.clone()).map_err(|_| "permissions must be a list of names".to_owned()),
                            };
                            accepted.and_then(|accepted| {
                                let id = params["id"].as_str().ok_or("Effect id required")?;
                                manager.install_with(id, &accepted)
                            })
                        };
                    result.map(|()| json!(true)).map_err(|e| (-32000,e))
                }
                None => Err((-32003,"Marketplace is unavailable".into())),
            }
        }
        "marketplace.enable" | "marketplace.disable" | "marketplace.uninstall" => {
            let engine = lock(engine);
            let id = params["id"].as_str().unwrap_or_default();
            engine.marketplace.as_ref().ok_or((-32003,"Marketplace is unavailable".into()))
                .and_then(|manager| {
                    let result = if method == "marketplace.uninstall" { manager.uninstall(id) }
                        else { manager.set_enabled(id, method == "marketplace.enable") };
                    result.map(|()|json!(true)).map_err(|e|(-32000,e))
                })
        }
        "daemon.version" => Ok(json!({
            "api_version": API_VERSION,
            "daemon_version": freergb_core::version(),
        })),
        "devices.list" => Ok(json!(lock(engine).devices())),
        "devices.layout" => params["id"]
            .as_str()
            .ok_or_else(|| invalid_params("expected device id"))
            .and_then(|id| {
                lock(engine)
                    .device_layout(id)
                    .map(|layout| json!(layout))
                    .ok_or((-32004, "device not found".into()))
            }),
        "events.subscribe" => crate::events::Subscription::new(engine, &params).map(|s| {
            let described = s.describe();
            subscription = Some(s);
            described
        }),
        "frames.push" => push_frame(engine, &params),
        "frames.release" => match &params["device"] {
            Value::Null => Ok(json!({"released": lock(engine).external.release(None)})),
            Value::String(id) => Ok(json!({"released": lock(engine).external.release(Some(id))})),
            _ => Err(invalid_params("device must be an id")),
        },
        "macros.device_keys.get" | "macros.device_keys.save" | "macros.device_keys.enable" => lock(engine).device_macro_call(method, &params).map_err(invalid_params),
        "keyboard.reactive.get" => Ok(lock(engine).keyboard_reactive()),
        "keyboard.reactive.disable" => Ok(lock(engine).keyboard.disable()),
        "keyboard.reactive.configure" => serde_json::from_value(params["config"].clone())
            .map_err(invalid_params)
            .and_then(|config| {
                lock(engine)
                    .keyboard
                    .configure(config)
                    .map(|()| json!(true))
                    .map_err(invalid_params)
            }),
        "keyboard.reactive.preview" => params["usage"]
            .as_u64()
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| invalid_params("expected USB keyboard usage"))
            .and_then(|usage| {
                lock(engine)
                    .keyboard
                    .preview(usage)
                    .map(|()| json!(true))
                    .map_err(invalid_params)
            }),
        "monitoring.sensors.list" => Ok(json!(lock(engine).monitoring_sensors())),
        "cooling.providers.list" => {
            let engine = lock(engine);
            let mut board = engine.mainboard.summary();
            if !engine.hardware_allowed {
                board.reason = "unavailable";
            }
            let mut providers = vec![board];
            if engine.hwmon.started() {
                providers.push(engine.hwmon.summary());
            }
            Ok(json!(providers))
        }
        // No path comes from the caller: only what Setup installed beside this program.
        "cooling.mainboard.enable" => std::env::current_exe()
            .ok()
            .and_then(|exe| freergb_client::mainboard::installed_library(exe.parent()?))
            .ok_or_else(|| "motherboard support is not set up".to_owned())
            .and_then(|library| lock(engine).enable_mainboard(library.into()))
            .map(|()| json!(true))
            .map_err(|e| (-32006, e)),
        "cooling.channels.list" => {
            let engine = lock(engine);
            let mut channels = engine.mainboard.channels();
            channels.extend(engine.hwmon.channels());
            channels.extend(engine.cooling_plugins.channels());
            Ok(json!(channels))
        }
        "cooling.hwmon.get" => Ok(lock(engine).hwmon.view()),
        "cooling.hwmon.set" => serde_json::from_value::<crate::hwmon::Assignment>(params.clone())
            .map_err(invalid_params)
            .and_then(|mut assignment| {
                let engine = lock(engine);
                engine
                    .onboarding
                    .require_safety()
                    .map_err(|e| (-32006, e))?;
                // What the user named a pump is one, whatever the request says.
                assignment.pump |= engine.channel_bindings.role(&assignment.channel_id)
                    == Some(ChannelRole::Pump);
                engine
                    .hwmon
                    .assign(assignment)
                    .map(|()| json!(true))
                    .map_err(|e| (-32006, e))
            }),
        "cooling.hwmon.identify" => params["channel_id"]
            .as_str()
            .ok_or_else(|| invalid_params("channel_id required"))
            .and_then(|channel| {
                let engine = lock(engine);
                engine
                    .onboarding
                    .require_safety()
                    .and_then(|()| engine.hwmon.identify(channel))
                    .map(|()| json!(true))
                    .map_err(|e| (-32006, e))
            }),
        "cooling.hwmon.release" => {
            let channel = params["channel_id"].as_str();
            lock(engine)
                .hwmon
                .release(channel)
                .map(|released| json!({"released": released}))
                .map_err(|e| (-32006, e))
        }
        "cooling.plugins.list" => {
            let engine = lock(engine);
            let catalog = engine
                .modules
                .as_ref()
                .map(|m| m.cooling_catalog())
                .unwrap_or_default();
            Ok(engine.cooling_plugins.view(&catalog))
        }
        "cooling.plugins.install" => params["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| invalid_params("id required"))
            .and_then(|id| {
                let engine = lock(engine);
                let manager = engine
                    .modules
                    .clone()
                    .ok_or((-32006, "hardware modules are disabled".to_string()))?;
                let report = engine.cooling_plugins.reporter();
                std::thread::Builder::new()
                    .name("cooling-plugin-install".into())
                    .spawn(move || report(&id, manager.install_cooling(&id).map_err(|e| e.to_string())))
                    .map(|_| json!(true))
                    .map_err(|e| (-32005, e.to_string()))
            }),
        "cooling.plugins.enable" => match (params["id"].as_str(), params["enabled"].as_bool()) {
            (Some(id), Some(enabled)) => lock(engine)
                .cooling_plugins
                .set_enabled(id, enabled)
                .map(|e| json!({"enabled": e}))
                .map_err(|e| (-32006, e)),
            _ => Err(invalid_params("id and enabled required")),
        },
        "cooling.plugins.set" => {
            serde_json::from_value::<crate::cooling_plugins::PluginAssignment>(params.clone())
                .map_err(invalid_params)
                .and_then(|assignment| {
                    let engine = lock(engine);
                    engine
                        .onboarding
                        .require_safety()
                        .map_err(|e| (-32006, e))?;
                    engine
                        .cooling_plugins
                        .assign(assignment)
                        .map(|()| json!(true))
                        .map_err(|e| (-32006, e))
                })
        }
        "cooling.plugins.release" => Ok(json!({"released": lock(engine)
            .cooling_plugins
            .release(params["plugin"].as_str(), params["channel"].as_str())})),
        "cooling.gpu.list" => Ok(lock(engine).gpu.view()),
        "cooling.gpu.set" => {
            serde_json::from_value::<crate::gpu_cooling::GpuAssignment>(params.clone())
                .map_err(invalid_params)
                .and_then(|assignment| {
                    let mut engine = lock(engine);
                    engine
                        .onboarding
                        .require_safety()
                        .map_err(|e| (-32006, e))?;
                    engine
                        .gpu
                        .assign(assignment)
                        .map(|()| json!(true))
                        .map_err(|e| (-32006, e))
                })
        }
        "cooling.gpu.release" => {
            let fan = params["fan_id"].as_str();
            lock(engine)
                .gpu
                .release_and_forget(fan)
                .map(|released| json!({"released": released}))
                .map_err(|e| (-32006, e))
        }
        "cooling.sessions.status" => Ok(json!(lock(engine).cooling_sessions.status())),
        "cooling.sessions.start" => serde_json::from_value(params.clone())
            .map_err(invalid_params)
            .and_then(|request: crate::cooling_sessions::StartRequest| {
                lock(engine)
                    .start_cooling(request)
                    .map(|job| json!({"job_id":job}))
                    .map_err(|error| (-32006, error))
            }),
        // Additive multi-channel API; single-job calls above stay unchanged.
        "cooling.sessions.list" => {
            let engine = lock(engine);
            Ok(json!({
                "active": engine.cooling_sessions.active(),
                "max_active": crate::cooling_sessions::MAX_ACTIVE,
                "assignments": engine.cooling_assignments.view(),
            }))
        }
        "cooling.sessions.stop_all" => {
            let mut engine = lock(engine);
            engine.cooling_assignments.forget_all();
            engine
                .cooling_sessions
                .stop_all()
                .map(|stopped| json!({"stopped": stopped}))
                .map_err(|error| (-32006, error))
        }
        "cooling.sessions.stop_channel" => params["control_id"]
            .as_str()
            .ok_or_else(|| invalid_params("control_id required"))
            .and_then(|control_id| {
                let mut engine = lock(engine);
                engine.cooling_assignments.forget(control_id);
                let jobs: Vec<u64> = engine
                    .cooling_sessions
                    .active()
                    .iter()
                    .filter(|j| j.control_id.as_deref() == Some(control_id))
                    .filter_map(|j| j.job_id)
                    .collect();
                for job in &jobs {
                    engine.cooling_sessions.stop(*job).map_err(|e| (-32006, e))?;
                }
                Ok(json!({"stopped": jobs.len()}))
            }),
        "cooling.background.get" => Ok(lock(engine).background.view()),
        "cooling.support.settings" => params["unrestricted_enabled"]
            .as_bool()
            .ok_or_else(|| invalid_params("unrestricted_enabled:boolean required"))
            .and_then(|enabled| {
                let mut engine = lock(engine);
                if enabled {
                    engine
                        .onboarding
                        .require_safety()
                        .map_err(|e| (-32006, e))?;
                }
                engine
                    .fan_support
                    .set_unrestricted(enabled)
                    .map_err(|e| (-32000, e))?;
                engine.hwmon.set_unrestricted(enabled);
                Ok(json!({"background_reapplied": !enabled && engine.reapply_background()}))
            }),
        "cooling.channels.unlock" | "cooling.channels.confirm_pump" => {
            let control_id = params["control_id"].as_str().unwrap_or_default().to_owned();
            let typed = params["confirmation"].as_str().unwrap_or_default().to_owned();
            let mut engine = lock(engine);
            engine
                .unlock_channel(&control_id, &typed, method == "cooling.channels.confirm_pump")
                .map(|()| json!(true))
                .map_err(|e| (-32006, e))
        }
        "cooling.channels.revoke" => params["control_id"]
            .as_str()
            .ok_or_else(|| invalid_params("control_id required"))
            .and_then(|control_id| {
                let mut engine = lock(engine);
                let removed = engine.fan_support.revoke(control_id).map_err(|e| (-32000, e))?;
                Ok(json!({"revoked": removed, "background_reapplied": removed && engine.reapply_background()}))
            }),
        "mainboard_rgb.test" => (|| {
            let key = params["key"].as_str().ok_or_else(|| (-32602, "Missing controller key".to_owned()))?;
            let index = params["index"].as_u64().ok_or_else(|| (-32602, "Missing header index".to_owned()))?;
            lock(engine).mainboard_rgb.start_test(key.to_owned(), index as usize).map_err(|e| (-32602, e))?;
            Ok(json!({"seconds": 6}))
        })(),
        "mainboard_rgb.light" => (|| {
            let key = params["key"].as_str().ok_or_else(|| invalid_params("Missing controller key"))?;
            let number = |name: &str| {
                let value = params[name].as_u64().and_then(|v| usize::try_from(v).ok());
                value.ok_or_else(|| invalid_params(format!("Missing {name}")))
            };
            if params["onboard"] == true {
                lock(engine).mainboard_rgb.light_onboard(key.to_owned()).map_err(invalid_params)?;
                return Ok(json!(true));
            }
            if params["mark"] == true {
                let (header, part) = (number("header")?, number("part")?);
                lock(engine).mainboard_rgb.light_start(key.to_owned(), header, part).map_err(invalid_params)?;
                return Ok(json!(true));
            }
            let (header, start, count) = (number("header")?, number("start")?, number("count")?);
            lock(engine).mainboard_rgb.light(key.to_owned(), header, start, count).map_err(invalid_params)?;
            Ok(json!(true))
        })(),
        "mainboard_rgb.balance" => serde_json::from_value::<HeaderBalance>(params.clone())
            .map_err(invalid_params)
            .and_then(|p| {
                let mut engine = lock(engine);
                engine.mainboard_rgb.set_balance(&p.key, p.header, p.balance).map_err(invalid_params)?;
                engine.keep_headers();
                if p.compare {
                    engine.compare_colors();
                }
                Ok(json!(true))
            }),
        "mainboard_rgb.place" => serde_json::from_value::<PartPlace>(params.clone())
            .map_err(invalid_params)
            .and_then(|p| {
                let mut engine = lock(engine);
                engine.mainboard_rgb.place(&p.key, p.header, p.part, p.region, p.orientation).map_err(invalid_params)?;
                Ok(json!(true))
            }),
        "mainboard_rgb.get" => Ok(lock(engine).mainboard_rgb_view()),
        "mainboard_rgb.save" => serde_json::from_value(params["settings"].clone())
            .map_err(invalid_params)
            .and_then(|settings: crate::mainboard_rgb::Settings| {
                let mut engine = lock(engine);
                let rewired = engine.mainboard_rgb.save(settings).map_err(|e| (-32602, e))?;
                engine.keep_headers();
                if !rewired {
                    return Ok(json!({"saved": true, "released": 0}));
                }
                // Reopened by the next periodic scan with the new header table
                // (or left alone when management was switched off).
                let released = engine.remove_devices(|id| is_mainboard_device(&id.0));
                Ok(json!({"saved": true, "released": released}))
            }),
        "network.get" => Ok(lock(engine).network.view()),
        "ram.get" => Ok(lock(engine).ram.view()),
        "network.set" => crate::network::set(engine, &params).map_err(invalid_params),
        "startup.allow_hardware" => {
            lock(engine).startup.allow();
            Ok(json!(true))
        }
        "openrgb.get" => Ok(lock(engine).openrgb.view()),
        "openrgb.set" => crate::openrgb::set(engine, &params).map_err(invalid_params),
        "openrgb.server.get" => Ok(lock(engine).openrgb_server.view()),
        "openrgb.server.set" => {
            crate::openrgb_server::set(engine, &params).map_err(invalid_params)
        }
        "onboarding.get" => Ok(lock(engine).onboarding.view()),
        "onboarding.complete" => lock(engine)
            .onboarding
            .complete()
            .map(|()| json!(true))
            .map_err(|e| (-32000, e)),
        "onboarding.reset" => lock(engine)
            .onboarding
            .reset()
            .map(|()| json!(true))
            .map_err(|e| (-32000, e)),
        "safety.acknowledge" => {
            let version = params["version"].as_u64().unwrap_or(0) as u32;
            let accepted = params["accepted"] == true;
            lock(engine)
                .onboarding
                .acknowledge(version, accepted)
                .map(|()| json!(true))
                .map_err(invalid_params)
        }
        "safety.revoke" => {
            // Lock new starts first, but attempt every release even if persistence fails.
            let mut engine = lock(engine);
            let mut errors = Vec::new();
            if let Err(error) = engine.onboarding.revoke_safety() {
                errors.push(format!("consent persistence: {error}"));
            }
            engine.cooling_assignments.forget_all();
            let sessions = engine.cooling_sessions.begin_drain();
            let plugins = engine.cooling_plugins.begin_drain();
            let hwmon = engine.hwmon.release(None).map(|_| ());
            let gpu = engine.gpu.release_and_forget(None).map(|_| ());
            // The confirmations may take long. Lighting, sensors and fan curves
            // need the engine meanwhile, and the caller an answer within 3 s.
            drop(engine);
            let deadline = std::time::Instant::now() + REVOKE_WAIT;
            for (backend, result) in [
                ("sessions", sessions.wait(deadline)),
                ("hwmon", hwmon),
                ("gpu", gpu),
                ("plugins", plugins.wait(deadline)),
            ] {
                if let Err(error) = result {
                    errors.push(format!("{backend}: {error}"));
                }
            }
            if errors.is_empty() {
                Ok(json!(true))
            } else {
                Err((-32006, errors.join("; ")))
            }
        }
        "cooling.service.get" => Ok(lock(engine).cooling_service.view()),
        "cooling.service.set" => serde_json::from_value::<crate::cooling_service::ServiceConfig>(
            json!({"version": 1, "mode": params["mode"], "boot_profile": params["boot_profile"]}),
        )
        .map_err(invalid_params)
        .and_then(|config| {
            lock(engine)
                .cooling_service
                .set(config)
                .map(|()| json!(true))
                .map_err(invalid_params)
        }),
        "cooling.profiles.list" => Ok(lock(engine).cooling_profiles.view()),
        "cooling.profiles.get" => params["name"]
            .as_str()
            .ok_or_else(|| invalid_params("name required"))
            .and_then(|name| {
                lock(engine)
                    .cooling_profiles
                    .get(name)
                    .map(|p| json!(p))
                    .ok_or((-32004, "Unknown cooling profile".into()))
            }),
        "cooling.profiles.save" => params["name"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| invalid_params("name required"))
            .and_then(|name| {
                let mut engine = lock(engine);
                // `profile`: complete profile; `channels`: background set only
                // (version 1); neither: the current complete configuration.
                let profile = if !params["profile"].is_null() {
                    serde_json::from_value(params["profile"].clone()).map_err(invalid_params)?
                } else if !params["channels"].is_null() {
                    serde_json::from_value::<crate::background::BackgroundRequest>(
                        json!({"channels": params["channels"]}),
                    )
                    .map_err(invalid_params)?
                    .into()
                } else {
                    engine.capture_profile().map_err(|e| (-32000, e))?
                };
                engine
                    .cooling_profiles
                    .save(&name, profile)
                    .map(|()| json!(true))
                    .map_err(invalid_params)
            }),
        "cooling.profiles.delete" => params["name"]
            .as_str()
            .ok_or_else(|| invalid_params("name required"))
            .and_then(|name| {
                lock(engine)
                    .cooling_profiles
                    .delete(name)
                    .map(|removed| json!({"deleted": removed}))
                    .map_err(|e| (-32000, e))
            }),
        "cooling.profiles.activate" => params["name"]
            .as_str()
            .ok_or_else(|| invalid_params("name required"))
            .and_then(|name| lock(engine).activate_profile(name).map_err(|e| (-32006, e))),
        "cooling.profiles.export" => params["name"]
            .as_str()
            .ok_or_else(|| invalid_params("name required"))
            .and_then(|name| {
                let engine = lock(engine);
                let board = engine
                    .mainboard
                    .summary()
                    .board
                    .map(|b| format!("{} {}", b.manufacturer, b.product));
                engine
                    .cooling_profiles
                    .export(name, board)
                    .map(|document| json!(document))
                    .map_err(|e| (-32004, e))
            }),
        "cooling.profiles.import" => (|| -> Result<Value, (i64, String)> {
            let text = match &params["document"] {
                Value::String(text) => text.clone(),
                Value::Null => return Err(invalid_params("document required")),
                document => document.to_string(),
            };
            let remap: std::collections::BTreeMap<String, String> =
                serde_json::from_value(params["remap"].clone()).unwrap_or_default();
            let mut engine = lock(engine);
            let board = engine
                .mainboard
                .summary()
                .board
                .map(|b| format!("{} {}", b.manufacturer, b.product));
            let devices: std::collections::BTreeSet<_> = engine
                .mainboard
                .channels()
                .iter()
                .filter_map(|c| crate::cooling_profiles::device_prefix(&c.sensor_id))
                .chain(
                    engine
                        .mainboard
                        .sensors()
                        .iter()
                        .filter_map(|s| crate::cooling_profiles::device_prefix(&s.sensor.id)),
                )
                .collect();
            let devices: Vec<_> = devices.into_iter().collect();
            let (name, profile, report) = crate::cooling_profiles::import(
                &text,
                &remap,
                &crate::cooling_profiles::Target {
                    board,
                    devices: &devices,
                },
            )
            .map_err(invalid_params)?;
            let name = params["name"].as_str().map(str::to_owned).unwrap_or(name);
            engine
                .cooling_profiles
                .save(&name, profile)
                .map_err(invalid_params)?;
            Ok(json!({"name": name, "report": report}))
        })(),
        "cooling.fancontrol.preview" => fancontrol_document(&params).and_then(|document| {
            lock(engine)
                .preview_fancontrol(&document)
                .map(|preview| json!(preview))
                .map_err(invalid_params)
        }),
        "cooling.fancontrol.import" => (|| -> Result<Value, (i64, String)> {
            let document = fancontrol_document(&params)?;
            let name = params["name"]
                .as_str()
                .ok_or_else(|| invalid_params("name required"))?;
            let fans: Vec<crate::fancontrol_import::Confirmation> =
                serde_json::from_value(params["fans"].clone()).map_err(invalid_params)?;
            let temperatures = match &params["temperatures"] {
                Value::Null => Default::default(),
                map => serde_json::from_value(map.clone()).map_err(invalid_params)?,
            };
            lock(engine)
                .import_fancontrol(&document, name, &fans, &temperatures)
                .map_err(invalid_params)
        })(),
        "cooling.support.get" => {
            let engine = lock(engine);
            Ok(engine.fan_support.view(
                engine.mainboard.summary().board.as_ref(),
                &engine.mainboard.channels(),
            ))
        }
        "cooling.background.apply" => serde_json::from_value(params.clone())
            .map_err(invalid_params)
            .and_then(|request: crate::background::BackgroundRequest| {
                let mut engine = lock(engine);
                let mut entries = Vec::new();
                for channel in &request.channels {
                    let policy = engine
                        .cooling_policy(&channel.control_id)
                        .map_err(|error| (-32006, error))?;
                    let bands = engine.plausibility(&channel.control_id);
                    entries.push(
                        crate::background::protected_entry(channel, &policy, bands.as_ref())
                            .map_err(invalid_params)?,
                    );
                }
                engine
                    .background
                    .apply(request, entries)
                    .map(|()| json!(true))
                    .map_err(|error| (-32006, error))
            }),
        "cooling.sessions.stop" => params["job_id"]
            .as_u64()
            .ok_or_else(|| invalid_params("job_id required"))
            .and_then(|job| {
                let mut engine = lock(engine);
                // An explicit stop also ends the remembered assignment.
                if let Some(control) = engine.cooling_sessions.active_control(job) {
                    engine.cooling_assignments.forget(&control);
                }
                engine
                    .cooling_sessions
                    .stop(job)
                    .map(|()| json!(true))
                    .map_err(|error| (-32006, error))
            }),
        "cooling.bindings.get" => {
            let engine = lock(engine);
            Ok(engine.channel_bindings.view(&board_channels(&engine)))
        }
        "cooling.bindings.save" => serde_json::from_value(params["config"].clone())
            .map_err(invalid_params)
            .and_then(|config| {
                let mut engine = lock(engine);
                let channels = board_channels(&engine);
                engine
                    .channel_bindings
                    .save(config, &channels)
                    .and_then(|()| {
                        let bindings = &engine.channel_bindings;
                        engine
                            .hwmon
                            .protect_pumps(|id| bindings.role(id) == Some(ChannelRole::Pump))
                            .map_err(crate::channel_bindings::SaveError::Io)
                    })
                    .map(|()| json!(true))
                    .map_err(|e| match e {
                        crate::channel_bindings::SaveError::Invalid(message) => {
                            invalid_params(message)
                        }
                        crate::channel_bindings::SaveError::Io(message) => (-32000, message),
                    })
            }),
        "cooling.status"
        | "cooling.sensors.sources"
        | "cooling.sensors.values"
        | "cooling.sensors.get"
        | "cooling.sensors.save"
        | "cooling.sensors.catalog"
        | "cooling.file_sensors.get"
        | "cooling.file_sensors.save"
        | "cooling.curve_set.get"
        | "cooling.curve_set.save"
        | "cooling.curve_set.values"
        | "cooling.curves.list"
        | "cooling.curves.save"
        | "cooling.curves.delete"
        | "cooling.preview"
        | "cooling.calibration.preview"
        | "macros.record.start"
        | "macros.record.stop"
        | "macros.record.status"
        | "macros.record.event"
        | "macros.list"
        | "macros.save"
        | "macros.delete"
        | "macros.run"
        | "macros.cancel"
        | "macros.status"
        | "macros.input.enable" => lock(engine)
            .controls
            .call(method, &params)
            .map_err(invalid_params),
        m if m.starts_with("modules.") => module_call(engine, m, &params),
        "plugins.list" => Ok(json!(lock(engine).plugins())),
        "plugins.start" | "plugins.stop" => params
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("expected plugin id from plugins.list"))
            .and_then(|id| {
                lock(engine)
                    .set_plugin_enabled(id, method == "plugins.start")
                    .map_err(|e| (-32005, e))
            })
            .map(|()| json!(true)),
        "diagnostics.get" => Ok(json!(lock(engine).diagnostics())),
        "diagnostics.bug_report" => Ok(crate::bug_report::create(engine)),
        "diagnostics.export" => {
            let engine = lock(engine);
            let mut report = crate::report::create(&engine);
            // Opt-in only: lets LHM-supported chips be promoted with evidence.
            if params["include_cooling_hardware"] == true {
                report["cooling_hardware"] = crate::report::cooling_hardware(&engine);
            }
            Ok(report)
        }
        "screen.monitors" => freergb_screen::monitors()
            .map(|monitors| json!(monitors))
            .map_err(|e| (-32000, e.to_string())),
        "screen.get" => Ok(json!(lock(engine).screen_settings())),
        "screen.set" => serde_json::from_value::<freergb_screen::CaptureSettings>(params)
            .map_err(invalid_params)
            .and_then(|settings| settings.validate().map(|()| settings).map_err(invalid_params))
            .and_then(|settings| {
                let mut engine = lock(engine);
                engine
                    .set_screen_settings(settings)
                    .map(|()| json!(engine.screen_settings()))
                    .map_err(|e| (-32000, e))
            }),
        "effects.list" => Ok(json!(EffectSpec::NAMES)),
        "effects.default" => params
            .get("name")
            .and_then(Value::as_str)
            .and_then(EffectSpec::default_for)
            .map(|s| json!(s))
            .ok_or_else(|| {
                invalid_params(format!(
                    "expected {{\"name\": one of {:?}}}",
                    EffectSpec::NAMES
                ))
            }),
        "effects.get" => Ok(json!(lock(engine).effect())),
        "effects.set" => serde_json::from_value::<EffectSpec>(params)
            .map_err(invalid_params)
            .and_then(|spec| spec.validate().map(|()| spec).map_err(invalid_params))
            .and_then(|spec| lock(engine).try_set_effect(spec)
                .map(|()| json!(true)).map_err(|e| (-32000, e))),
        "custom_effects.list"
        | "custom_effects.save"
        | "custom_effects.get"
        | "custom_effects.delete" => custom_effect_call(engine, method, &params),
        "color.set" => params
            .get("color")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("expected {\"color\": \"#rrggbb\"}"))
            .and_then(|s| s.parse::<Rgb>().map_err(invalid_params))
            .and_then(|color| lock(engine).try_set_effect(EffectSpec::Solid { color })
                .map(|()| json!(true)).map_err(|e| (-32000, e))),
        "devices.set_region" => {
            let id = params.get("id").and_then(Value::as_str);
            let region = serde_json::from_value::<freergb_core::Region>(params.clone())
                .ok()
                .filter(freergb_core::Region::is_valid);
            match (id, region) {
                (Some(id), Some(r)) => {
                    if lock(engine).set_device_region(id, r) {
                        Ok(json!(true))
                    } else {
                        Err((-32004, format!("no device with id {id:?}")))
                    }
                }
                _ => Err(invalid_params(
                    "expected {\"id\", \"x\", \"y\" in 0..=1, \"w\", \"h\" in 0.01..=1}",
                )),
            }
        }
        "devices.set_orientation" => {
            let id = params.get("id").and_then(Value::as_str);
            // All three fields are optional, but a misspelt one must not reset.
            let known = params.as_object().is_some_and(|o| {
                o.keys()
                    .all(|k| matches!(k.as_str(), "id" | "rotation" | "flip_x" | "flip_y"))
            });
            let orientation =
                serde_json::from_value::<freergb_core::Orientation>(params.clone()).ok();
            match (id, orientation) {
                (Some(id), Some(o)) if known => {
                    if lock(engine).set_device_orientation(id, o) {
                        Ok(json!(true))
                    } else {
                        Err((-32004, format!("no device with id {id:?}")))
                    }
                }
                _ => Err(invalid_params(
                    "expected {\"id\", \"rotation\"?: 0..359, \"flip_x\"?, \"flip_y\"?}",
                )),
            }
        }
        "devices.split" => serde_json::from_value::<SplitParams>(params.clone())
            .map_err(invalid_params)
            .and_then(|p| {
                let regions = [Some(p.region), p.block.as_ref().map(|b| b.region)];
                if regions.iter().flatten().any(|r| !r.is_valid()) {
                    return Err(invalid_params("x, y must be in 0..=1, w, h in 0.01..=1"));
                }
                lock(engine).split_device(&p.id, p.region, p.block).map_err(invalid_params)?;
                Ok(json!(true))
            }),
        "devices.place_block" => serde_json::from_value::<BlockPlace>(params.clone())
            .map_err(invalid_params)
            .and_then(|p| {
                if p.region.is_some_and(|r| !r.is_valid()) {
                    return Err(invalid_params("x, y must be in 0..=1, w, h in 0.01..=1"));
                }
                if !lock(engine).place_block(&p.id, p.region, p.orientation) {
                    return Err((-32004, format!("nothing is placed apart on {:?}", p.id)));
                }
                Ok(json!(true))
            }),
        "layouts.history" => Ok(json!({ "undo": lock(engine).can_undo_placement() })),
        "layouts.remember" => {
            lock(engine).remember_placement(false);
            Ok(json!(true))
        }
        "layouts.undo" => Ok(json!(lock(engine).undo_placement())),
        m if m.starts_with("device_effects.") => device_effect_call(engine, m, &params),
        "layouts.list" | "layouts.save" | "layouts.load" | "layouts.delete" | "layouts.export"
        | "layouts.import" => {
            layout_call(engine, method, &params)
        }
        "colors.match" => (|| {
            let view = match &params {
                Value::Null => None,
                Value::Object(p) if p.is_empty() => None,
                _ => {
                    let p: MatchParams =
                        serde_json::from_value(params.clone()).map_err(invalid_params)?;
                    Some(p.view().map_err(invalid_params)?)
                }
            };
            lock(engine).match_colors(view).map_err(invalid_params)?;
            Ok(json!(true))
        })(),
        "devices.set_balance" => {
            let balance = serde_json::from_value::<freergb_core::Balance>(params["balance"].clone())
                .ok()
                .filter(|b| b.is_valid());
            match (params["id"].as_str(), balance) {
                (Some(id), Some(balance)) => {
                    if lock(engine).set_device_balance(id, balance) {
                        Ok(json!(true))
                    } else {
                        Err((-32004, format!("no device with id {id:?}")))
                    }
                }
                _ => Err(invalid_params(
                    "expected {\"id\", \"balance\": {\"red\", \"green\", \"blue\", \"brightness\"?: 0..=100}}",
                )),
            }
        }
        "devices.set_gamma" => {
            let range = f64::from(crate::state::MIN_GAMMA)..=f64::from(crate::state::MAX_GAMMA);
            let value = params["value"].as_f64().filter(|v| range.contains(v));
            match (params["id"].as_str(), value) {
                (Some(id), Some(v)) => {
                    if lock(engine).set_device_gamma(id, v as f32) {
                        Ok(json!(true))
                    } else {
                        Err((-32004, format!("no device with id {id:?}")))
                    }
                }
                _ => Err(invalid_params("expected {\"id\": string, \"value\": 1.0..=3.0}")),
            }
        }
        "devices.set_brightness" => {
            let id = params.get("id").and_then(Value::as_str);
            let value = params
                .get("value")
                .and_then(Value::as_f64)
                .filter(|v| (0.0..=2.0).contains(v));
            match (id, value) {
                (Some(id), Some(v)) => {
                    if lock(engine).set_device_brightness(id, v as f32) {
                        Ok(json!(true))
                    } else {
                        Err((-32004, format!("no device with id {id:?}")))
                    }
                }
                _ => Err(invalid_params(
                    "expected {\"id\": \"…\", \"value\": 0.0..=2.0}",
                )),
            }
        }
        "cooling.fans.pause" => params["paused"]
            .as_bool()
            .ok_or_else(|| invalid_params("paused:boolean required"))
            .and_then(|paused| {
                // Live sessions first (explicit firmware return), then the
                // background channels in the protected service.
                let helper = {
                    let mut engine = lock(engine);
                    engine.set_cooling_paused(paused);
                    // GPU fans return to driver auto (or resume) alongside.
                    if let Err(error) = engine.gpu.set_paused(paused) {
                        tracing::warn!(%error, "GPU fan pause incomplete");
                    }
                    engine.background.helper()
                };
                let hwmon = {
                    let engine = lock(engine);
                    engine
                        .hwmon
                        .started()
                        .then(|| engine.hwmon.set_paused(paused))
                };
                if let Some(result) = hwmon {
                    let state = result.map_err(|e| (-32006, e))?;
                    if helper.is_none() {
                        return Ok(json!({"paused": state}));
                    }
                }
                // Without the service, the fans above were all there are.
                let Some(helper) = helper else {
                    return Ok(json!({"paused": paused}));
                };
                crate::background::set_paused(&helper, paused)
                    .map(|state| json!({"paused": state}))
                    .map_err(|e| (-32006, e))
            }),
        "lighting.status" => Ok(json!({"paused": lock(engine).lighting_paused()})),
        "lighting.pause" => params["paused"]
            .as_bool()
            .ok_or_else(|| invalid_params("paused:boolean required"))
            .map(|paused| {
                let mut e = lock(engine);
                let released = e.set_lighting_paused(paused);
                if let (false, Some(manager)) = (paused, &e.modules) {
                    // Bring the devices back now, not at the next regular scan.
                    manager.rescan.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                tracing::info!(paused, released, "lighting switched");
                json!({"paused": paused, "released": released})
            }),
        "brightness.set" => params
            .get("value")
            .and_then(Value::as_f64)
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or_else(|| invalid_params("expected {\"value\": 0.0..=1.0}"))
            .map(|v| {
                lock(engine).set_brightness(v as f32);
                json!(true)
            }),
        m if m.starts_with("automation.") => crate::automation::call(engine, m, &params),
        m if m.starts_with("backup.") => crate::backup::call(engine, m, &params),
        "profiles.list" | "profiles.save" | "profiles.load" | "profiles.delete" => {
            profile_call(engine, method, &params)
        }
        "daemon.shutdown" => {
            shutdown = true;
            Ok(json!(true))
        }
        "daemon.shutdown_if" => {
            if let Some(expected) = params["expected_executable"]
                .as_str()
                .filter(|p| std::path::Path::new(p).is_absolute())
            {
                let expected = std::path::Path::new(expected).canonicalize().ok();
                let actual = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.canonicalize().ok());
                shutdown = match (expected, actual) {
                    (Some(expected), Some(actual)) => {
                        #[cfg(windows)]
                        {
                            expected.to_string_lossy().to_lowercase()
                                == actual.to_string_lossy().to_lowercase()
                        }
                        #[cfg(not(windows))]
                        {
                            expected == actual
                        }
                    }
                    _ => false,
                };
                Ok(json!(shutdown))
            } else {
                Err((
                    -32602,
                    "expected_executable must be an absolute path".into(),
                ))
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };

    let resp = match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, msg)) => error(id, code, msg),
    };
    Reply {
        line: resp.to_string(),
        shutdown,
        subscription,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fancontrol_import_saves_a_profile_but_starts_nothing() {
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        let base = "/lpc/nct6701d/0";
        engine.mainboard.load_for_test(&serde_json::json!({
            "version":1,"status":"ready","message":"fixture","hardware":[{"id":base,"name":"Fixture","sensors":[
                {"id":format!("{base}/control/0"),"name":"Fan #1","kind":"control","value":40.0,"age_ms":0,"control_available":true},
                {"id":format!("{base}/fan/0"),"name":"Fan #1","kind":"fan","value":900.0,"age_ms":0,"control_available":false},
                {"id":"/amdcpu/0/temperature/2","name":"Tctl","kind":"temperature","value":40.0,"age_ms":0,"control_available":false}]}]
        }));
        let engine = Arc::new(Mutex::new(engine));
        let document = include_str!("../tests/fixtures/fancontrol.json");
        let request = serde_json::json!({"id":1,"method":"cooling.fancontrol.import","params":{
            "document":document,"name":"FanControl","fans":[{"fan":format!("{base}/control/0"),
            "control_id":format!("{base}/control/0"),"rpm_id":format!("{base}/fan/0"),"confirmed_fan":true}]}})
        .to_string();
        let reply = call(&engine, &request);
        assert_eq!(reply["result"]["name"], "FanControl", "{reply}");
        // The safety notice is not acknowledged: activation would refuse.
        assert_eq!(reply["result"]["not_ready"].as_array().unwrap().len(), 1);
        {
            let engine = lock(&engine);
            assert!(engine.cooling_sessions.active().is_empty());
            assert!(engine.cooling_assignments.requests().is_empty());
            assert_eq!(engine.cooling_profiles.active(), None);
            let saved = engine.cooling_profiles.get("FanControl").unwrap();
            assert_eq!(saved.assignments.as_ref().unwrap().len(), 1);
        }
        // An existing profile is never replaced.
        assert_eq!(call(&engine, &request)["error"]["code"], -32602);
        // Without confirmed fans nothing is saved, and a document is required.
        let empty = call(&engine, r#"{"id":2,"method":"cooling.fancontrol.preview"}"#);
        assert_eq!(empty["error"]["code"], -32602);
        let mut unconfirmed: serde_json::Value = serde_json::from_str(&request).unwrap();
        unconfirmed["params"]["name"] = "Other".into();
        unconfirmed["params"]["fans"] = serde_json::json!([]);
        let reply = call(&engine, &unconfirmed.to_string());
        assert!(reply["result"]["name"].is_null(), "{reply}");
        assert!(lock(&engine).cooling_profiles.get("Other").is_none());
    }

    #[test]
    fn safety_revoke_reports_persistence_failure_but_still_releases() {
        use crate::gpu_cooling::{simulated::SimulatedGpu, GpuAssignment, GpuCooling, GpuMode};
        let sim = SimulatedGpu::with_fans(&["fan0"]);
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        // A file used as a parent forces persistence to fail, without hardware IO.
        let path =
            std::env::temp_dir().join(format!("freergb-revoke-failure-{}", std::process::id()));
        std::fs::write(&path, b"fixture").unwrap();
        engine.onboarding =
            crate::onboarding::Onboarding::default().with_file(path.join("onboarding.json"));
        let gpu_state =
            std::env::temp_dir().join(format!("freergb-revoke-gpu-failure-{}", std::process::id()));
        engine.gpu = GpuCooling::new(vec![Box::new(sim.clone())], Some(gpu_state.clone()));
        engine.gpu.start();
        engine
            .gpu
            .assign(GpuAssignment {
                fan_id: "fan0".into(),
                mode: GpuMode::Manual { percent: 65.0 },
            })
            .unwrap();
        let engine = Arc::new(Mutex::new(engine));
        let reply = call(&engine, r#"{"id":1,"method":"safety.revoke"}"#);
        assert_eq!(reply["error"]["code"], -32006);
        assert!(reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("consent persistence"));
        assert!(!sim.fan("fan0").manual);
        assert!(!lock(&engine).onboarding.safety_acknowledged());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(gpu_state).unwrap();
    }

    #[test]
    fn safety_revoke_leaves_the_engine_free_while_a_session_returns_its_fan() {
        use std::time::{Duration, Instant};
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        engine.cooling_sessions = crate::cooling_sessions::CoolingSessions::stuck_for_test();
        let engine = Arc::new(Mutex::new(engine));
        let begun = Instant::now();
        let revoke = std::thread::spawn({
            let engine = engine.clone();
            move || call(&engine, r#"{"id":1,"method":"safety.revoke"}"#)
        });
        let mut longest = Duration::ZERO;
        while !revoke.is_finished() {
            let asked = Instant::now();
            drop(lock(&engine));
            longest = longest.max(asked.elapsed());
            std::thread::sleep(Duration::from_millis(5));
        }
        let reply = revoke.join().unwrap();
        assert!(begun.elapsed() < Duration::from_secs(3), "client deadline");
        assert!(longest < Duration::from_secs(1), "blocked for {longest:?}");
        // Not confirmed, so not reported as done.
        assert!(reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("still being returned"));
    }

    #[test]
    fn safety_revoke_releases_active_mock_gpu_channels() {
        use crate::gpu_cooling::{simulated::SimulatedGpu, GpuAssignment, GpuCooling, GpuMode};
        let sim = SimulatedGpu::with_fans(&["fan0", "fan1"]);
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        engine
            .onboarding
            .acknowledge(crate::onboarding::SAFETY_TEXT_VERSION, true)
            .unwrap();
        let gpu_state =
            std::env::temp_dir().join(format!("freergb-revoke-gpu-success-{}", std::process::id()));
        engine.gpu = GpuCooling::new(vec![Box::new(sim.clone())], Some(gpu_state.clone()));
        engine.gpu.start();
        for id in ["fan0", "fan1"] {
            engine
                .gpu
                .assign(GpuAssignment {
                    fan_id: id.into(),
                    mode: GpuMode::Manual { percent: 65.0 },
                })
                .unwrap();
            assert!(sim.fan(id).manual);
        }
        let engine = Arc::new(Mutex::new(engine));
        let reply = call(&engine, r#"{"id":1,"method":"safety.revoke"}"#);
        assert_eq!(reply["result"], true);
        assert!(!lock(&engine).onboarding.safety_acknowledged());
        for id in ["fan0", "fan1"] {
            assert!(!sim.fan(id).manual);
            assert_eq!(sim.fan(id).duty, 30.0);
        }
        assert!(!gpu_state.join("gpu-control-journal.json").exists());
        std::fs::remove_dir(gpu_state).unwrap();
    }

    #[test]
    fn cooling_sessions_disabled_and_invalid_requests_use_rpc_errors() {
        use super::*;
        use freergb_core::Rgb;
        use freergb_effects::EffectSpec;
        use std::sync::{Arc, Mutex};
        let e: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let status = call(&e, r#"{"id":1,"method":"cooling.sessions.status"}"#);
        assert_eq!(status["result"]["state"], "disabled");
        assert_eq!(status["result"]["available"], false);
        for (params, code) in [
            (serde_json::json!({}), -32602),
            (
                serde_json::json!({"mode":"calibration","control_id":"/lpc/nct6701d/0/control/2","rpm_id":"/lpc/nct6701d/0/fan/2","temperature_id":"/lpc/nct6701d/0/temperature/1","confirmed_fan":true}),
                -32006,
            ),
        ] {
            let reply = call(
                &e,
                &serde_json::json!({"id":2,"method":"cooling.sessions.start","params":params})
                    .to_string(),
            );
            assert_eq!(reply["error"]["code"], code);
        }
        assert_eq!(
            call(
                &e,
                r#"{"id":3,"method":"cooling.sessions.stop","params":{}}"#
            )["error"]["code"],
            -32602
        );
        assert_eq!(
            call(
                &e,
                r#"{"id":4,"method":"cooling.sessions.stop","params":{"job_id":1}}"#
            )["error"]["code"],
            -32006
        );
    }
    #[test]
    fn guarded_shutdown_requires_the_actual_executable() {
        let e: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let current = std::env::current_exe().unwrap();
        for (expected, stop) in [
            (current.clone(), true),
            (current.parent().unwrap().to_path_buf(), false),
        ] {
            let reply = handle_line(&e, &json!({"id":1,"method":"daemon.shutdown_if","params":{"expected_executable":expected}}).to_string());
            assert_eq!(reply.shutdown, stop);
            assert_eq!(
                serde_json::from_str::<Value>(&reply.line).unwrap()["result"],
                json!(stop)
            );
        }
        let reply = handle_line(
            &e,
            r#"{"id":1,"method":"daemon.shutdown_if","params":{"expected_executable":"relative.exe"}}"#,
        );
        assert!(!reply.shutdown);
        assert!(reply.line.contains("-32602"));
    }
    use super::*;
    use crate::engine::Engine;
    use freergb_core::LedLayout;
    use freergb_device_api::VirtualDevice;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    fn call(e: &SharedEngine, req: &str) -> Value {
        serde_json::from_str(&handle_line(e, req).line).unwrap()
    }

    #[test]
    fn screen_settings_are_validated_and_returned() {
        let e: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::default_for("solid").unwrap(),
            30,
        )));
        let set = r#"{"id":1,"method":"screen.set","params":{"region":{"x":0.0,"y":0.0,"w":0.5,"h":1.0},"fps":20}}"#;
        assert_eq!(call(&e, set)["result"]["fps"], 20);
        let got = call(&e, r#"{"id":2,"method":"screen.get"}"#);
        assert_eq!(got["result"]["region"]["w"], 0.5);
        assert_eq!(got["result"]["ignore_black_bars"], true);
        for bad in [r#"{"fps":0}"#, r#"{"unknown":1}"#] {
            let request = format!(r#"{{"id":3,"method":"screen.set","params":{bad}}}"#);
            assert_eq!(call(&e, &request)["error"]["code"], -32602, "{bad}");
        }
    }

    #[test]
    fn channel_annotations_do_not_enable_hardware_and_invalid_saves_preserve_state() {
        let e = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let read = r#"{"id":1,"method":"cooling.bindings.get"}"#;
        let initial = call(&e, read)["result"].clone();
        assert_eq!(initial["config"], json!({"version":1,"bindings":[]}));
        let config = json!({"version":1,"bindings":[{
            "provider":"mainboard.lhm","device_id":"board","control_id":"pwm-7",
            "tachometer_id":"rpm-2","header":"CPU_FAN","role":"fan","electrical_mode":"pwm"
        }]});
        let request = |config| {
            json!({"id":2,"method":"cooling.bindings.save","params":{"config":config}}).to_string()
        };
        assert_eq!(call(&e, &request(config.clone()))["result"], true);
        let current = call(&e, read)["result"].clone();
        assert_eq!(current["assignments"][0]["state"], "unavailable");
        assert_eq!(current["assignments"][0]["hardware_verified"], false);
        assert_eq!(current["assignments"][0]["writable"], false);
        let mut invalid = config;
        invalid["bindings"][0]["header"] = json!("");
        assert_eq!(call(&e, &request(invalid))["error"]["code"], -32602);
        assert_eq!(call(&e, read)["result"], current);
        assert!(!lock(&e).mainboard.summary().control_enabled);
    }

    #[test]
    fn calibration_preview_remains_stateless_and_pumps_are_excluded() {
        let e = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let request = |role| {
            json!({"id":1,"method":"cooling.calibration.preview","params":{"role":role,"critical_c":85,"samples":[{"at_ms":0,"applied_sequence":1,"rpm":0,"rpm_age_ms":0,"temperature_c":40,"temperature_age_ms":0}]}}).to_string()
        };
        let out = call(&e, &request("fan"))["result"].clone();
        assert_eq!(out["simulated"], true);
        assert_eq!(out["hardware_control"], false);
        assert_eq!(out["final_output"]["phase"], "restoring");
        assert_eq!(out["final_output"]["duty_percent"], 100);
        assert_eq!(call(&e, &request("pump"))["error"]["code"], -32602);
        assert!(!lock(&e).mainboard.summary().control_enabled);
    }

    #[test]
    fn keyboard_api_is_additive_and_preview_never_enables_capture() {
        let e = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLUE },
            30,
        )));
        let r = call(&e, r#"{"id":1,"method":"keyboard.reactive.get"}"#);
        assert_eq!(r["result"]["config"]["enabled"], false);
        assert_eq!(
            call(
                &e,
                r#"{"id":2,"method":"keyboard.reactive.preview","params":{"usage":4}}"#
            )["result"],
            true
        );
        assert_eq!(
            call(
                &e,
                r#"{"id":3,"method":"keyboard.reactive.preview","params":{"usage":65535}}"#
            )["error"]["code"],
            -32602
        );
        assert_eq!(
            call(
                &e,
                r#"{"id":4,"method":"keyboard.reactive.configure","params":{"config":{}}}"#
            )["error"]["code"],
            -32602
        );
        let r = call(&e, r#"{"id":5,"method":"keyboard.reactive.disable"}"#);
        assert_eq!(
            r["result"],
            json!({"stopped":true,"persisted":false,"error":null})
        );
        assert_eq!(lock(&e).keyboard.status()["state"], "disabled");
        assert_eq!(lock(&e).effect(), &EffectSpec::Solid { color: Rgb::BLUE });
    }

    #[test]
    fn recording_api_is_explicit_volatile_and_validated() {
        let e = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let rpc = |method, params| {
            call(
                &e,
                &json!({"id":1,"method":method,"params":params}).to_string(),
            )
        };
        assert_eq!(
            rpc("macros.record.start", json!({}))["error"]["code"],
            -32602
        );
        assert_eq!(
            rpc("macros.record.start", json!({"session":"fixture"}))["result"],
            true
        );
        assert_eq!(
            rpc("macros.record.start", json!({"session":"other"}))["error"]["code"],
            -32602
        );
        assert_eq!(rpc("macros.status", json!({}))["result"]["recording"], true);
        rpc(
            "macros.record.event",
            json!({"session":"fixture","event":{"type":"text","text":"private fixture"}}),
        );
        assert_eq!(rpc("macros.list", json!({}))["result"], json!({}));
        let status = rpc("macros.record.status", json!({}));
        assert!(!status.to_string().contains("private fixture"));
        assert_eq!(
            rpc(
                "macros.record.stop",
                json!({"session":"fixture","discard":"bad"})
            )["error"]["code"],
            -32602
        );
        assert_eq!(
            rpc(
                "macros.record.stop",
                json!({"session":"fixture","discard":true})
            )["result"],
            Value::Null
        );
        assert_eq!(
            rpc(
                "macros.device_keys.save",
                json!({"bindings":[{"device_id":"missing","usage":63,"macro_name":"Missing"}]})
            )["error"]["code"],
            -32602
        );
        assert_eq!(
            rpc("macros.device_keys.get", json!({}))["result"]["enabled"],
            false
        );
    }

    #[test]
    fn invalid_effects_and_unknown_plugins_do_not_mutate_engine() {
        let initial = EffectSpec::Solid { color: Rgb::GREEN };
        let e = Arc::new(Mutex::new(Engine::new(initial.clone(), 30)));
        for spec in [
            json!({"type":"rainbow_wave", "speed":1e38, "scale":1}),
            json!({"type":"layers", "layers":[{"effect":{"type":"color_cycle", "period_ms":0}}]}),
        ] {
            let req = json!({"id":1,"method":"effects.set","params":spec});
            assert_eq!(call(&e, &req.to_string())["error"]["code"], -32602);
            assert_eq!(*lock(&e).effect(), initial);
        }
        assert_eq!(
            call(&e, r#"{"id":2,"method":"plugins.list"}"#)["result"],
            json!([])
        );
        assert_eq!(
            call(
                &e,
                r#"{"id":3,"method":"plugins.start","params":{"id":"not-trusted"}}"#
            )["error"]["code"],
            -32005
        );
        assert_eq!(
            call(&e, r#"{"id":4,"method":"plugins.stop","params":{}}"#)["error"]["code"],
            -32602
        );
    }

    #[test]
    fn color_brightness_and_devices() {
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30);
        let dev = VirtualDevice::new("api test", LedLayout::strip(2));
        let log = dev.frame_log();
        engine.add_device(Box::new(dev));
        let e: SharedEngine = Arc::new(Mutex::new(engine));

        let r = call(
            &e,
            r##"{"jsonrpc":"2.0","id":1,"method":"color.set","params":{"color":"#00ff00"}}"##,
        );
        assert_eq!(r["result"], json!(true));
        let r = call(
            &e,
            r#"{"jsonrpc":"2.0","id":2,"method":"brightness.set","params":{"value":0.5}}"#,
        );
        assert_eq!(r["id"], json!(2));

        // Devices run on worker threads: wait for the connect, then the frame.
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while lock(&e).devices()[0].status != freergb_device_api::DeviceStatus::Connected {
            assert!(Instant::now() < deadline, "device did not connect");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        lock(&e).tick(Instant::now());
        while log.total() == 0 {
            assert!(Instant::now() < deadline, "frame did not arrive");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(log.last().unwrap().colors()[0], Rgb::new(0, 128, 0));

        let r = call(&e, r#"{"jsonrpc":"2.0","id":3,"method":"devices.list"}"#);
        assert_eq!(r["result"][0]["info"]["id"], json!("virtual:api-test"));
        assert_eq!(r["result"][0]["status"], json!("Connected"));
    }

    #[test]
    fn a_layout_brings_its_headers_to_another_board() {
        let dir = std::env::temp_dir().join(format!("freergb-layout-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let start = |name: &str, board: &str| {
            let mut engine = Engine::new(EffectSpec::default_for("solid").unwrap(), 30)
                .with_state_file(dir.join(name).join("state.json"));
            let device = VirtualDevice::new("board", LedLayout::strip(4))
                .with_id(format!("hid:{board}:serial"));
            engine.add_device(Box::new(device));
            std::sync::Arc::new(std::sync::Mutex::new(engine))
        };
        let ok = |e: &SharedEngine, method: &str, params: Value| {
            let r = call(
                e,
                &json!({"id": 1, "method": method, "params": params}).to_string(),
            );
            assert!(r.get("error").is_none(), "{method}: {r}");
            r["result"].clone()
        };
        let from = start("from", "0b05:19af");
        let header = json!({
            "leds": 12, "balance": {"red": 2.77, "green": 2.77, "blue": 100.0},
            "parts": [{"kind": "fan", "name": "Rear", "leds": 12}],
        });
        let settings = json!({"enabled": true, "controllers": {"0b05:19af": [header]}});
        ok(&from, "mainboard_rgb.save", json!({"settings": settings}));
        ok(&from, "layouts.save", json!({"name": "Mine"}));
        let file = ok(&from, "layouts.export", json!({"name": "Mine"}));

        let to = start("to", "0b05:1939");
        ok(
            &to,
            "layouts.import",
            json!({"name": "Theirs", "layout": file}),
        );
        ok(&to, "layouts.load", json!({"name": "Theirs"}));
        let there = lock(&to).current_placement().headers;
        assert_eq!(there.keys().collect::<Vec<_>>(), ["0b05:1939"]);
        assert_eq!(there["0b05:1939"][0].parts[0].name, "Rear");
        assert_eq!(there["0b05:1939"][0].balance.red, 2.77);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn orientation_and_named_layouts_survive_restarts() {
        let dir = std::env::temp_dir().join(format!("freergb-layouts-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = dir.join("state.json");
        let start = || {
            let mut engine = Engine::new(EffectSpec::default_for("solid").unwrap(), 30)
                .with_state_file(state.clone());
            engine.add_device(Box::new(VirtualDevice::new("strip", LedLayout::strip(4))));
            std::sync::Arc::new(std::sync::Mutex::new(engine))
        };
        let e = start();
        let ok = |e: &SharedEngine, req: &str| {
            let r = call(e, req);
            assert!(r.get("error").is_none(), "{req}: {r}");
            r["result"].clone()
        };
        let placed = |e: &SharedEngine| {
            let d = ok(e, r#"{"id":0,"method":"devices.list"}"#)[0].clone();
            (
                d["orientation"]["rotation"].clone(),
                d["region"]["w"].clone(),
            )
        };

        ok(
            &e,
            r#"{"id":1,"method":"devices.set_orientation","params":{"id":"virtual:strip","rotation":90,"flip_x":true}}"#,
        );
        ok(
            &e,
            r#"{"id":2,"method":"devices.set_region","params":{"id":"virtual:strip","x":0,"y":0,"w":0.5,"h":1}}"#,
        );
        ok(
            &e,
            r#"{"id":3,"method":"layouts.save","params":{"name":"Senkrecht"}}"#,
        );
        ok(
            &e,
            r#"{"id":4,"method":"profiles.save","params":{"name":"Abend"}}"#,
        );
        ok(
            &e,
            r#"{"id":5,"method":"devices.set_orientation","params":{"id":"virtual:strip"}}"#,
        );
        assert_eq!(placed(&e), (json!(0), json!(0.5)));

        ok(
            &e,
            r#"{"id":6,"method":"layouts.load","params":{"name":"Senkrecht"}}"#,
        );
        assert_eq!(placed(&e), (json!(90), json!(0.5)));
        drop(e);
        let e = start();
        assert_eq!(placed(&e), (json!(90), json!(0.5)), "restart");

        ok(
            &e,
            r#"{"id":7,"method":"devices.set_orientation","params":{"id":"virtual:strip","rotation":180}}"#,
        );
        ok(
            &e,
            r#"{"id":8,"method":"profiles.load","params":{"name":"Abend"}}"#,
        );
        assert_eq!(placed(&e), (json!(90), json!(0.5)), "profile");

        assert_eq!(
            ok(&e, r#"{"id":9,"method":"layouts.list"}"#),
            json!(["Senkrecht"])
        );
        ok(
            &e,
            r#"{"id":10,"method":"layouts.delete","params":{"name":"Senkrecht"}}"#,
        );
        for (req, code) in [
            (
                r#"{"id":1,"method":"layouts.load","params":{"name":"Senkrecht"}}"#,
                -32004,
            ),
            (
                r#"{"id":2,"method":"layouts.save","params":{"name":"../x"}}"#,
                -32602,
            ),
            (
                r#"{"id":3,"method":"devices.set_orientation","params":{"id":"virtual:strip","rotation":360}}"#,
                -32602,
            ),
            (
                r#"{"id":4,"method":"devices.set_orientation","params":{"id":"virtual:strip","rotate":90}}"#,
                -32602,
            ),
            (
                r#"{"id":5,"method":"devices.set_orientation","params":{"id":"nope"}}"#,
                -32004,
            ),
        ] {
            assert_eq!(call(&e, req)["error"]["code"], code, "{req}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn leds_get_a_place_apart_and_changes_of_the_layout_go_back() {
        let mut engine = Engine::new(EffectSpec::default_for("solid").unwrap(), 30);
        engine.add_device(Box::new(VirtualDevice::new("pad", LedLayout::strip(10))));
        for _ in 0..200 {
            if !engine.lit_devices().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let e: SharedEngine = Arc::new(Mutex::new(engine));
        let ask = |method: &str, params: Value| {
            call(
                &e,
                &json!({"id": 1, "method": method, "params": params}).to_string(),
            )
        };
        let id = "virtual:pad";
        let region = |x: f32, w: f32| json!({"x": x, "y": 0.0, "w": w, "h": 0.5});
        let device = || ask("devices.list", json!(null))["result"][0].clone();
        assert_eq!(ask("layouts.history", json!(null))["result"]["undo"], false);

        ask("layouts.remember", json!(null));
        let block = json!({"leds": [8, 9], "region": region(0.5, 0.25)});
        let split = json!({"id": id, "region": region(0.0, 0.5), "block": block});
        assert_eq!(ask("devices.split", split)["result"], true);
        {
            let e = lock(&e);
            let layout = e.device_layout(id).unwrap();
            let device = &e.devices()[0];
            let places = freergb_core::led_places(
                &layout,
                device.region,
                device.orientation,
                device.block.as_ref(),
            );
            let near = |led: usize, x: f32| assert!((places[led].0 - x).abs() < 1e-5, "{led}");
            near(0, 0.03125);
            near(7, 0.46875);
            near(8, 0.5625);
            near(9, 0.6875);
        }
        ask("layouts.remember", json!(null));
        let place = json!({"id": id, "region": region(0.75, 0.25)});
        assert_eq!(ask("devices.place_block", place)["result"], true);
        assert_eq!(device()["block"]["region"]["x"], 0.75);
        assert_eq!(ask("layouts.undo", json!(null))["result"], true);
        assert_eq!(device()["block"]["region"]["x"], 0.5);
        assert_eq!(ask("layouts.undo", json!(null))["result"], true);
        assert!(device()["block"].is_null() && device()["region"]["w"] == 1.0);
        assert_eq!(ask("layouts.undo", json!(null))["result"], false);

        for leds in [
            json!([]),
            json!([10]),
            json!([1, 1]),
            json!([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
        ] {
            let block = json!({"leds": leds, "region": region(0.5, 0.25)});
            let split = json!({"id": id, "region": region(0.0, 0.5), "block": block});
            assert_eq!(ask("devices.split", split)["error"]["code"], -32602);
        }
    }

    #[test]
    fn device_regions_split_a_gradient() {
        let mut engine = Engine::new(
            EffectSpec::Gradient {
                from: Rgb::RED,
                to: Rgb::BLUE,
                angle_deg: 0.0,
            },
            30,
        );
        let left = VirtualDevice::new("left", LedLayout::strip(1));
        let right = VirtualDevice::new("right", LedLayout::strip(1));
        let (ll, rl) = (left.frame_log(), right.frame_log());
        engine.add_device(Box::new(left));
        engine.add_device(Box::new(right));
        let e: SharedEngine = Arc::new(Mutex::new(engine));

        let r = call(
            &e,
            r#"{"id":1,"method":"devices.set_region","params":{"id":"virtual:left","x":0,"y":0,"w":0.1,"h":1}}"#,
        );
        assert_eq!(r["result"], json!(true));
        call(
            &e,
            r#"{"id":2,"method":"devices.set_region","params":{"id":"virtual:right","x":0.9,"y":0,"w":0.1,"h":1}}"#,
        );
        let bad = call(
            &e,
            r#"{"id":3,"method":"devices.set_region","params":{"id":"virtual:left","x":0,"y":0,"w":0,"h":1}}"#,
        );
        assert_eq!(bad["error"]["code"], json!(-32602));
        assert_eq!(
            call(&e, r#"{"id":4,"method":"devices.list"}"#)["result"][1]["region"]["x"],
            json!(0.9f32)
        );

        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while lock(&e)
            .devices()
            .iter()
            .any(|d| d.status != freergb_device_api::DeviceStatus::Connected)
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        lock(&e).tick(Instant::now());
        while ll.total() == 0 || rl.total() == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (l, r) = (
            ll.last().unwrap().colors()[0],
            rl.last().unwrap().colors()[0],
        );
        assert!(l.r > 200 && l.b < 60, "left device shows the red end: {l}");
        assert!(
            r.b > 200 && r.r < 60,
            "right device shows the blue end: {r}"
        );
    }

    #[test]
    fn custom_effects_library_and_validation() {
        let root = std::env::temp_dir().join(format!("freergb-api-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let e: SharedEngine = Arc::new(Mutex::new(
            Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30)
                .with_profiles_dir(root.join("profiles")),
        ));
        let nested = r#"{"id":1,"method":"effects.set","params":{"type":"layers","layers":[{"effect":{"type":"layers","layers":[]}}]}}"#;
        assert_eq!(call(&e, nested)["error"]["code"], json!(-32602));

        let save = r#"{"id":2,"method":"custom_effects.save","params":{"name":"Party","effect":{"type":"layers","layers":[{"effect":{"type":"solid","color":{"r":9,"g":9,"b":9}},"blend":"add","opacity":0.5}]}}}"#;
        assert_eq!(call(&e, save)["result"], json!(true));
        assert_eq!(
            call(&e, r#"{"id":3,"method":"custom_effects.list"}"#)["result"],
            json!(["Party"])
        );
        let got = call(
            &e,
            r#"{"id":4,"method":"custom_effects.get","params":{"name":"Party"}}"#,
        );
        assert_eq!(got["result"]["layers"][0]["blend"], json!("add"));
        let set = json!({"id": 5, "method": "effects.set", "params": got["result"]}).to_string();
        assert_eq!(call(&e, &set)["result"], json!(true));
        assert_eq!(
            call(&e, r#"{"id":6,"method":"effects.get"}"#)["result"]["type"],
            json!("layers")
        );
        let missing = call(
            &e,
            r#"{"id":7,"method":"custom_effects.get","params":{"name":"Nope"}}"#,
        );
        assert_eq!(missing["error"]["code"], json!(-32004));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn per_device_brightness() {
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::WHITE }, 30);
        let dev = VirtualDevice::new("dimmed", LedLayout::strip(1));
        let log = dev.frame_log();
        engine.add_device(Box::new(dev));
        let e: SharedEngine = Arc::new(Mutex::new(engine));

        let r = call(
            &e,
            r#"{"id":1,"method":"devices.set_brightness","params":{"id":"virtual:dimmed","value":0.5}}"#,
        );
        assert_eq!(r["result"], json!(true));
        let r = call(
            &e,
            r#"{"id":2,"method":"devices.set_brightness","params":{"id":"nope","value":0.5}}"#,
        );
        assert_eq!(r["error"]["code"], json!(-32004));
        let r = call(
            &e,
            r#"{"id":3,"method":"devices.set_brightness","params":{"id":"virtual:dimmed","value":2.5}}"#,
        );
        assert_eq!(r["error"]["code"], json!(-32602));
        assert_eq!(
            call(&e, r#"{"id":4,"method":"devices.list"}"#)["result"][0]["brightness"],
            json!(0.5)
        );

        // Colour depth: kept in range, listed, and saved with the state.
        let depth = |value: &str| {
            let request = format!(
                r#"{{"id":6,"method":"devices.set_gamma","params":{{"id":"virtual:dimmed","value":{value}}}}}"#
            );
            call(&e, &request)
        };
        assert_eq!(
            call(&e, r#"{"id":4,"method":"devices.list"}"#)["result"][0]["gamma"],
            json!(1.0)
        );
        assert_eq!(depth("9")["error"]["code"], json!(-32602));
        assert_eq!(depth("2.5")["result"], json!(true));
        assert_eq!(lock(&e).current_state().device_gamma["virtual:dimmed"], 2.5);
        assert_eq!(depth("1")["result"], json!(true));

        // Global 0.5 x device 0.5 = 0.25 -> 64.
        call(
            &e,
            r#"{"id":5,"method":"brightness.set","params":{"value":0.5}}"#,
        );
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while lock(&e).devices()[0].status != freergb_device_api::DeviceStatus::Connected {
            assert!(Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        lock(&e).tick(Instant::now());
        while log.total() == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(log.last().unwrap().colors()[0], Rgb::new(64, 64, 64));
    }

    #[test]
    fn device_effects_over_api_survive_profiles_and_restarts() {
        let root =
            std::env::temp_dir().join(format!("freergb-api-device-fx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let start = || -> SharedEngine {
            let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30)
                .with_state_file(root.join("state.json"));
            engine.add_device(Box::new(VirtualDevice::new("strip", LedLayout::strip(4))));
            Arc::new(Mutex::new(engine))
        };
        let e = start();
        let rpc = |e: &SharedEngine, method: &str, params: Value| {
            call(
                e,
                &json!({"id":1,"method":method,"params":params}).to_string(),
            )
        };
        // A profile as older versions wrote it.
        std::fs::create_dir_all(root.join("profiles")).unwrap();
        std::fs::write(
            root.join("profiles/Alt.json"),
            r#"{"effect":{"type":"solid","color":{"r":9,"g":9,"b":9}},"brightness":0.5}"#,
        )
        .unwrap();

        let id = "virtual:strip";
        let red = json!({"type":"solid","color":{"r":255,"g":0,"b":0}});
        assert!(rpc(&e, "devices.list", json!({}))["result"][0]
            .get("effects")
            .is_none());
        for params in [
            json!({"id":id,"effect":red}),
            json!({"id":id,"zone":"Ende","leds":[3,2],"effect":{"type":"color_cycle","period_ms":5000},"span":"canvas"}),
        ] {
            assert_eq!(rpc(&e, "device_effects.set", params)["result"], true);
        }
        let both = rpc(&e, "device_effects.list", json!({}))["result"].clone();
        assert_eq!(both[id]["effect"], red);
        assert_eq!(both[id]["zones"][0]["leds"], json!([2, 3]));
        assert_eq!(
            rpc(&e, "devices.list", json!({}))["result"][0]["effects"],
            both[id]
        );
        for (params, code) in [
            (json!({"id":"nope","effect":red}), -32004),
            (json!({"id":id,"zone":"Unbekannt","effect":red}), -32004),
            (json!({"id":id}), -32602),
            (json!({"id":id,"effect":red,"zones":"typo"}), -32602),
            (
                json!({"id":id,"effect":{"type":"color_cycle","period_ms":0}}),
                -32602,
            ),
            (
                json!({"id":id,"zone":"Neu","leds":[3],"effect":red}),
                -32602,
            ),
        ] {
            let reply = rpc(&e, "device_effects.set", params.clone());
            assert_eq!(reply["error"]["code"], code, "{params}");
        }
        assert_eq!(rpc(&e, "device_effects.list", json!({}))["result"], both);

        rpc(&e, "profiles.save", json!({"name":"Bunt"}));
        assert_eq!(
            rpc(&e, "profiles.load", json!({"name":"Alt"}))["result"],
            true
        );
        assert_eq!(
            rpc(&e, "device_effects.list", json!({}))["result"],
            json!({})
        );
        rpc(&e, "profiles.load", json!({"name":"Bunt"}));
        assert_eq!(rpc(&e, "device_effects.list", json!({}))["result"], both);
        drop(e);

        let e = start();
        assert_eq!(rpc(&e, "device_effects.list", json!({}))["result"], both);
        assert_eq!(
            rpc(&e, "device_effects.clear", json!({}))["result"]["cleared"],
            1
        );
        drop(e);
        assert!(!std::fs::read_to_string(root.join("state.json"))
            .unwrap()
            .contains("device_effects"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn profiles_round_trip_over_api() {
        let dir = std::env::temp_dir().join(format!("freergb-api-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let e: SharedEngine = Arc::new(Mutex::new(
            Engine::new(EffectSpec::Solid { color: Rgb::BLACK }, 30).with_profiles_dir(dir.clone()),
        ));

        call(
            &e,
            r##"{"id":1,"method":"color.set","params":{"color":"#ff8800"}}"##,
        );
        call(
            &e,
            r#"{"id":2,"method":"brightness.set","params":{"value":0.25}}"#,
        );
        let r = call(
            &e,
            r#"{"id":3,"method":"profiles.save","params":{"name":"Abend"}}"#,
        );
        assert_eq!(r["result"], json!(true));

        call(
            &e,
            r##"{"id":4,"method":"color.set","params":{"color":"#0000ff"}}"##,
        );
        call(
            &e,
            r#"{"id":5,"method":"brightness.set","params":{"value":1.0}}"#,
        );
        assert_eq!(
            call(&e, r#"{"id":6,"method":"profiles.list"}"#)["result"],
            json!(["Abend"])
        );

        call(
            &e,
            r#"{"id":7,"method":"profiles.load","params":{"name":"Abend"}}"#,
        );
        let fx = call(&e, r#"{"id":8,"method":"effects.get"}"#);
        assert_eq!(fx["result"]["color"], json!({"r": 255, "g": 136, "b": 0}));
        let d = call(&e, r#"{"id":9,"method":"diagnostics.get"}"#);
        assert_eq!(d["result"]["brightness"], json!(0.25));

        let r = call(
            &e,
            r#"{"id":10,"method":"profiles.load","params":{"name":"../x"}}"#,
        );
        assert_eq!(r["error"]["code"], json!(-32602));
        let r = call(
            &e,
            r#"{"id":11,"method":"profiles.load","params":{"name":"Fehlt"}}"#,
        );
        assert_eq!(r["error"]["code"], json!(-32004));
        let r = call(
            &e,
            r#"{"id":12,"method":"profiles.delete","params":{"name":"Abend"}}"#,
        );
        assert_eq!(r["result"], json!(true));
        let _ = std::fs::remove_dir_all(dir);

        let off: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        assert_eq!(
            call(&off, r#"{"id":1,"method":"profiles.list"}"#)["error"]["code"],
            json!(-32003)
        );
    }

    #[test]
    fn effects_set_and_errors() {
        let e: SharedEngine = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let r = call(
            &e,
            r#"{"jsonrpc":"2.0","id":1,"method":"effects.set","params":{"type":"rainbow_wave","speed":0.2,"scale":2.0}}"#,
        );
        assert_eq!(r["result"], json!(true));
        assert_eq!(
            call(&e, r#"{"id":2,"method":"effects.get"}"#)["result"]["type"],
            json!("rainbow_wave")
        );

        assert_eq!(call(&e, "not json")["error"]["code"], json!(-32700));
        assert_eq!(call(&e, r#"{"id":3}"#)["error"]["code"], json!(-32600));
        assert_eq!(
            call(&e, r#"{"id":4,"method":"nope"}"#)["error"]["code"],
            json!(-32601)
        );
        let r = call(
            &e,
            r#"{"id":5,"method":"brightness.set","params":{"value":3}}"#,
        );
        assert_eq!(r["error"]["code"], json!(-32602));
        assert!(handle_line(&e, r#"{"id":6,"method":"daemon.shutdown"}"#).shutdown);
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HeaderBalance {
    key: String,
    header: usize,
    balance: freergb_core::Balance,
    /// Shows one colour everywhere for a moment.
    #[serde(default)]
    compare: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitParams {
    id: String,
    /// The place of the rest of the device.
    region: freergb_core::Region,
    #[serde(default)]
    block: Option<freergb_core::Block>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockPlace {
    id: String,
    region: Option<freergb_core::Region>,
    orientation: Option<freergb_core::Orientation>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MatchParams {
    /// A device, or else `key` and `header`.
    id: Option<String>,
    key: Option<String>,
    header: Option<usize>,
    #[serde(default)]
    balance: freergb_core::Balance,
    color: [u8; 3],
    #[serde(default = "all")]
    others: f32,
}

fn all() -> f32 {
    1.0
}

impl MatchParams {
    fn view(self) -> Result<crate::engine::MatchView, String> {
        use crate::engine::{MatchTarget, MatchView};
        let target = match (self.id, self.key, self.header) {
            (Some(id), None, None) => MatchTarget::Device(id),
            (None, Some(key), Some(header)) => MatchTarget::Header { key, header },
            _ => return Err("expected \"id\", or \"key\" and \"header\"".into()),
        };
        if !self.balance.is_valid() || !(0.0..=1.0).contains(&self.others) {
            return Err("balance or others out of range".into());
        }
        let [r, g, b] = self.color;
        Ok(MatchView {
            target,
            balance: self.balance,
            color: freergb_core::Rgb::new(r, g, b),
            others: self.others,
        })
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PartPlace {
    key: String,
    header: usize,
    part: usize,
    region: Option<freergb_core::Region>,
    orientation: Option<freergb_core::Orientation>,
}

/// Device ids opened by motherboard RGB adapters (`hid:vvvv:pppp:serial`).
fn is_mainboard_device(id: &str) -> bool {
    if id.starts_with("module:") {
        return crate::mainboard_rgb::device_key(id).is_some();
    }
    let mut parts = id.split(':');
    let (Some("hid"), Some(vid), Some(pid)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let (Ok(vid), Ok(pid)) = (u16::from_str_radix(vid, 16), u16::from_str_radix(pid, 16)) else {
        return false;
    };
    // Any interface of the controller: the registry knows the adapter family.
    [(0xFF72, 0x00A1), (0xFF89, 0x00CC), (0x0001, 0x0000)]
        .iter()
        .any(|(page, usage)| {
            freergb_protocols::registry::match_interface(vid, pid, *page, *usage)
                .is_some_and(|m| freergb_protocols::registry::is_mainboard_rgb(m.adapter))
        })
}

#[cfg(test)]
mod mainboard_rgb_tests {
    #[test]
    fn headers_rpc_saves_six_slots_and_rejects_conflicted_tests_without_hardware() {
        use super::*;
        use freergb_core::Rgb;
        use freergb_effects::EffectSpec;
        use std::sync::{Arc, Mutex};
        let engine = Arc::new(Mutex::new(crate::engine::Engine::new(
            EffectSpec::Solid { color: Rgb::BLACK },
            30,
        )));
        let call = |method: &str, params: Value| -> Value {
            serde_json::from_str(
                &handle_line(
                    &engine,
                    &json!({"id":1,"method":method,"params":params}).to_string(),
                )
                .line,
            )
            .unwrap()
        };
        let settings = json!({"enabled":true,"controllers":{"048d:5711":[{"leds":1},{"leds":2},{"leds":3},{"leds":4},{"leds":5},{"leds":6}]}});
        assert_eq!(
            call("mainboard_rgb.save", json!({"settings":settings}))["result"]["saved"],
            true
        );
        assert_eq!(
            call("mainboard_rgb.get", json!({}))["result"]["settings"],
            settings
        );
        assert_eq!(
            call("mainboard_rgb.test", json!({"key":"048d:5711","index":5}))["result"]["seconds"],
            6
        );
        assert_eq!(
            call("mainboard_rgb.test", json!({"key":"048d:5711","index":6}))["error"]["code"],
            -32602
        );
        assert_eq!(
            call("mainboard_rgb.test", json!({"index":0}))["error"]["code"],
            -32602
        );
        lock(&engine)
            .mainboard_rgb
            .set_vendor_software(vec!["MSI Center"]);
        assert_eq!(
            call("mainboard_rgb.test", json!({"key":"048d:5711","index":0}))["error"]["code"],
            -32602
        );
    }

    #[test]
    fn mainboard_device_ids_are_recognised() {
        assert!(super::is_mainboard_device("hid:0b05:19af:ABC"));
        assert!(super::is_mainboard_device("hid:048d:5702:noserial"));
        assert!(!super::is_mainboard_device("hid:1b1c:1bfd:x"));
        assert!(!super::is_mainboard_device("virtual:0"));
        assert!(super::is_mainboard_device(
            "module:msi-motherboard:1462:7b12:fixture"
        ));
        assert!(!super::is_mainboard_device(
            "module:msi-keyboard:1462:1234:fixture"
        ));
    }
}
