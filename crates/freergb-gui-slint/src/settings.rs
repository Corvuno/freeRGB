//! Settings: appearance, language, updates, plugins and version information.

use crate::ctx::{on_ui, Ctx};
use crate::i18n::{self, t, tf};
use crate::prefs::{self, Prefs};
use crate::ui::{OpenRgbRow, Palette, PluginRow, Settings, Theme, Tone, Tr};
use serde_json::{json, Value};
use slint::language::ColorScheme;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

const PREFS: &str = "window.json";
/// Shared with the other clients.
const AUTOMATIC: &str = "automatic-updates.json";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);

enum Task {
    Check,
    Download,
    Install,
    Automatic(bool),
}

/// Names the version, and the service's own when that is another one.
fn window_title(service: Option<&str>) -> String {
    let version = freergb_core::version();
    match service {
        Some(service) if service != version => {
            format!(
                "freeRGB {version} · {}: {service}",
                t("settings.about.service")
            )
        }
        _ => format!("freeRGB {version}"),
    }
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Settings>();
    let prefs = Rc::new(RefCell::new(prefs::read::<Prefs>(PREFS)));

    i18n::set_language(prefs.borrow().language.as_deref());
    let mut names: Vec<SharedString> = vec![t("settings.language.auto").into()];
    names.extend(
        i18n::LOCALES
            .iter()
            .map(|(tag, _)| SharedString::from(i18n::language_name(tag))),
    );
    g.set_languages(ModelRc::new(VecModel::from(names)));
    let chosen = prefs.borrow().language.clone();
    g.set_language(
        i18n::LOCALES
            .iter()
            .position(|(tag, _)| Some(*tag) == chosen.as_deref())
            .map_or(0, |i| i as i32 + 1),
    );
    let (c, p) = (ctx.clone(), prefs.clone());
    g.on_set_language(move |i| {
        let tag = usize::try_from(i - 1)
            .ok()
            .and_then(|i| i18n::LOCALES.get(i))
            .map(|(tag, _)| (*tag).to_owned());
        i18n::set_language(tag.as_deref());
        p.borrow_mut().language = tag;
        save(&c, &p.borrow());
        let ui = c.ui();
        let tr = ui.global::<Tr>();
        tr.set_revision(tr.get_revision() + 1);
        c.refresh();
    });

    g.set_theme(prefs.borrow().theme.clamp(0, 2));
    apply_theme(ctx, prefs.borrow().theme);
    let (c, p) = (ctx.clone(), prefs);
    g.on_set_theme(move |theme| {
        p.borrow_mut().theme = theme;
        save(&c, &p.borrow());
        apply_theme(&c, theme);
    });

    g.set_version(freergb_core::version().into());
    ctx.ui().set_window_title(window_title(None).into());
    let (tx, rx) = mpsc::channel();
    let automatic = prefs::read::<bool>(AUTOMATIC);
    g.set_update_automatic(automatic);
    std::thread::Builder::new()
        .name("updates".into())
        .spawn(move || updates(&rx, automatic))
        .expect("spawn update thread");
    let sender = |task: fn() -> Task| {
        let tx = tx.clone();
        move || {
            let _ = tx.send(task());
        }
    };
    g.on_check_updates(sender(|| Task::Check));
    g.on_download_update(sender(|| Task::Download));
    g.on_install_update(sender(|| Task::Install));
    g.on_set_automatic(move |on| {
        let _ = tx.send(Task::Automatic(on));
    });

    let c = ctx.clone();
    g.on_toggle_plugin(move |id, start| {
        let method = if start {
            "plugins.start"
        } else {
            "plugins.stop"
        };
        c.act(method, json!({ "id": id.as_str() }), "");
    });
    let c = ctx.clone();
    g.on_set_openrgb(move |on| c.act("openrgb.set", json!({ "enabled": on }), ""));
    let c = ctx.clone();
    g.on_set_server(move |on| c.act("openrgb.server.set", json!({ "enabled": on }), ""));
    ctx.on_slice(|ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Settings>();
        match slice {
            "connection" => {
                let service = value["daemon_version"].as_str();
                ui.set_window_title(window_title(service).into());
                g.set_connected(value["connected"] == true);
                g.set_service(
                    service
                        .map_or_else(|| t("settings.about.notConnected"), str::to_owned)
                        .into(),
                );
            }
            "openrgb" => show_openrgb(&g, value),
            "openrgb_server" => {
                g.set_server_available(value["available"] == true);
                g.set_server_on(value["settings"]["enabled"] == true);
                g.set_server_state(server_state(value).into());
            }
            "plugins" => {
                let rows: Vec<_> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(plugin_row)
                    .collect();
                g.set_plugins(ModelRc::new(VecModel::from(rows)));
            }
            _ => {}
        }
    });
}

fn save(ctx: &Ctx, prefs: &Prefs) {
    if let Err(error) = prefs::write(PREFS, prefs) {
        ctx.toast_error(&error.to_string());
    }
}

/// 0 follows the system, 1 light, 2 dark.
fn apply_theme(ctx: &Ctx, theme: i32) {
    let ui = ctx.ui();
    let palette = ui.global::<Palette>();
    palette.set_color_scheme(match theme {
        1 => ColorScheme::Light,
        2 => ColorScheme::Dark,
        _ => ColorScheme::Unknown,
    });
    ui.global::<Theme>().set_choice(theme);
}

fn show_openrgb(g: &Settings, view: &Value) {
    // Off limits with `--no-hardware`.
    g.set_openrgb_available(view["available"] == true);
    g.set_openrgb_on(view["settings"]["enabled"] == true);
    let (state, tone) = match view["state"].as_str() {
        Some("connected") => ("settings.openrgb.connected", Tone::Success),
        Some("waiting") => ("settings.openrgb.waiting", Tone::Warning),
        _ => ("settings.openrgb.off", Tone::Neutral),
    };
    g.set_openrgb_state(t(state).into());
    g.set_openrgb_tone(tone);
    let problem = match view["own_devices_paused"].as_str() {
        Some(reason) => tf("settings.openrgb.paused", &[("reason", reason)]),
        None => view["error"].as_str().unwrap_or_default().to_owned(),
    };
    g.set_openrgb_problem(problem.into());
    let rows: Vec<_> = view["controllers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(openrgb_row)
        .collect();
    g.set_openrgb_devices(ModelRc::new(VecModel::from(rows)));
}

fn server_state(view: &Value) -> String {
    if let Some(error) = view["error"].as_str() {
        return error.to_owned();
    }
    let names: Vec<_> = view["clients"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if names.is_empty() {
        return String::new();
    }
    tf("settings.server.clients", &[("names", &names.join(", "))])
}

fn openrgb_row(controller: &Value) -> OpenRgbRow {
    let detail = match controller["unsupported"].as_str() {
        Some(reason) => tf("settings.openrgb.unsupported", &[("reason", reason)]),
        None => tf(
            "layout.leds",
            &[
                ("n", &controller["leds"].as_u64().unwrap_or(0).to_string()),
                ("vendor", controller["vendor"].as_str().unwrap_or_default()),
            ],
        ),
    };
    OpenRgbRow {
        name: controller["name"].as_str().unwrap_or_default().into(),
        detail: detail.into(),
    }
}

fn plugin_row(plugin: &Value) -> PluginRow {
    let on = |key: &str| plugin[key] == true;
    let access = if plugin["access"] == "virtual" {
        "settings.plugins.virtual"
    } else {
        "settings.plugins.hardware"
    };
    let (state, tone) = if plugin["last_error"].is_string() {
        ("settings.plugins.error", Tone::Danger)
    } else if !on("enabled") {
        ("settings.plugins.stopped", Tone::Neutral)
    } else if plugin["status"].is_null() {
        ("settings.plugins.starting", Tone::Warning)
    } else {
        ("settings.plugins.running", Tone::Success)
    };
    let detail = match plugin["last_error"].as_str() {
        Some(error) => error.to_owned(),
        None if !on("allowed") => t("settings.plugins.notAllowed"),
        None => t(access),
    };
    PluginRow {
        id: plugin["id"].as_str().unwrap_or_default().into(),
        name: plugin["name"].as_str().unwrap_or_default().into(),
        detail: detail.into(),
        state: t(state).into(),
        tone,
        running: on("enabled"),
        allowed: on("allowed"),
    }
}

/// Update checks and downloads block, so they run on their own thread.
fn updates(tasks: &mpsc::Receiver<Task>, mut automatic: bool) {
    let mut found: Option<freergb_update::Update> = None;
    let mut installer = None;
    let mut next = automatic.then_some(Task::Check);
    loop {
        let task = match next.take() {
            Some(task) => task,
            None => match tasks.recv_timeout(CHECK_INTERVAL) {
                Ok(task) => task,
                Err(mpsc::RecvTimeoutError::Timeout) if automatic => Task::Check,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
        };
        let mut message: Box<dyn FnOnce() -> String + Send> = Box::new(String::new);
        on_ui(|ctx| ctx.ui().global::<Settings>().set_update_busy(true));
        match task {
            Task::Automatic(on) => {
                automatic = on;
                if let Err(error) = prefs::write(AUTOMATIC, &on) {
                    message = Box::new(move || error.to_string());
                } else if on {
                    next = Some(Task::Check);
                }
            }
            Task::Check => {
                installer = None;
                found = None;
                match freergb_update::check() {
                    Ok(Some(update)) => {
                        let version = update.version.clone();
                        message = Box::new(move || {
                            tf("settings.updates.found", &[("version", &version)])
                        });
                        found = Some(update);
                        if automatic {
                            next = Some(Task::Download);
                        }
                    }
                    Ok(None) => {
                        message = Box::new(|| {
                            tf(
                                "settings.updates.upToDate",
                                &[("current", env!("CARGO_PKG_VERSION"))],
                            )
                        });
                    }
                    Err(error) => message = Box::new(move || error),
                }
            }
            Task::Download => {
                if let Some(update) = &found {
                    let folder = prefs::config_root()
                        .unwrap_or_else(std::env::temp_dir)
                        .join("updates");
                    match freergb_update::download(update, &folder) {
                        Ok(path) => {
                            installer = Some(path);
                            message = Box::new(|| t("settings.updates.ready"));
                        }
                        Err(error) => message = Box::new(move || error),
                    }
                }
            }
            Task::Install => {
                if let (Some(path), Some(update)) = (&installer, &found) {
                    if let Err(error) = freergb_update::install_verified(path, update) {
                        message = Box::new(move || error);
                    }
                }
            }
        }
        let (available, ready) = (found.is_some(), installer.is_some());
        on_ui(move |ctx| {
            let ui = ctx.ui();
            let g = ui.global::<Settings>();
            g.set_update_busy(false);
            g.set_update_available(available);
            g.set_update_ready(ready);
            // Translated here, because catalogues live on the UI thread.
            g.set_update_message(message().into());
        });
    }
}
