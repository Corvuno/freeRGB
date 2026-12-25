//! freeRGB GUI in Slint with a shadcn/ui look. Holds no device logic: every
//! action is a call to freergbd, made off the UI thread (see `ctx`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod access;
mod automation;
mod backup;
mod bug_report;
mod cooling;
mod ctx;
mod devices;
mod dialog;
mod effect_texts;
mod headers;
mod i18n;
mod keyboard;
mod layout_file;
mod lighting;
mod live;
mod macros;
mod marketplace;
mod matching;
mod matrix;
mod models;
mod monitoring;
mod onboarding;
mod portable;
mod prefs;
mod profiles;
mod scene;
mod screen;
mod sensors;
mod service;
mod settings;
mod startup;
mod strips;
mod targets;
mod tour;

#[allow(unsafe_code, clippy::all)]
mod ui {
    slint::include_modules!();
}

use i18n::{t, tf};
use serde_json::Value;
use slint::ComponentHandle;
use ui::{AppWindow, ColorCode, Shell, Tr};

/// Run by the user on the host; a Flatpak cannot install udev rules itself.
const UDEV_COMMAND: &str = "flatpak run --command=cat io.github.leotrax3d.freeRGB /app/share/freergb/60-freergb.rules | sudo tee /etc/udev/rules.d/60-freergb.rules >/dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger";

fn main() -> std::process::ExitCode {
    if portable::handed_over() {
        return std::process::ExitCode::SUCCESS;
    }
    if std::env::args_os().any(|arg| arg == service::AUTOSTART) {
        return service::autostart();
    }
    startup::run(open)
}

fn open(software: bool) -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let tr = ui.global::<Tr>();
    tr.on_lookup(|key, _| t(&key).into());
    let code = ui.global::<ColorCode>();
    code.on_text(|color| headers::hex(color).into());
    code.on_valid(|text| lighting::parse_hex(&text).is_some());
    code.on_parse(|text| lighting::parse_hex(&text).unwrap_or_default());
    tr.on_lookup_named(|key, name, _| tf(&key, &[("name", &name)]).into());

    let ctx = ctx::Ctx::new(&ui);
    settings::init(&ctx);
    lighting::init(&ctx);
    matching::init(&ctx);
    devices::init(&ctx);
    strips::init(&ctx);
    profiles::init(&ctx);
    headers::init(&ctx);
    matching::init(&ctx);
    keyboard::init(&ctx);
    onboarding::init(&ctx);
    tour::init(&ctx);
    screen::init(&ctx);
    macros::init(&ctx);
    automation::init(&ctx);
    backup::init(&ctx);
    bug_report::init(&ctx);
    marketplace::init(&ctx);
    cooling::init(&ctx);
    monitoring::init(&ctx);
    service::init(&ctx);
    access::init(&ctx);
    ctx.on_slice(shell_state);

    let shell = ui.global::<Shell>();
    let c = ctx.clone();
    shell.on_allow_hardware(move || c.act("startup.allow_hardware", serde_json::Value::Null, ""));
    let c = ctx.clone();
    shell.on_close_banner(move || {
        CLOSED.with_borrow_mut(|closed| *closed = background(&c.slice("diagnostics")));
        shell_state(&c, "diagnostics", &Value::Null);
    });
    shell.set_flatpak(std::path::Path::new("/.flatpak-info").exists());
    let weak = ui.as_weak();
    shell.on_copy_udev_command(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_copy(UDEV_COMMAND.into());
        }
    });
    let pages = ctx.clone();
    shell.on_page_changed(move |page| pages.set_page(page));
    // `--page N` opens a page directly (used for screenshots and shortcuts).
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--page") {
        shell.set_page(args.next().and_then(|n| n.parse().ok()).unwrap_or(0));
    }
    ctx.set_page(shell.get_page());
    startup::watch(software);
    portable::stop_on_close(&ctx);
    ui.run()
}

thread_local! {
    /// The background programs whose hint was closed.
    static CLOSED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Names of other lighting programs that run beside freeRGB.
fn background(diagnostics: &Value) -> String {
    let names = diagnostics["background_software"].as_array();
    let names = names.into_iter().flatten().filter_map(Value::as_str);
    names.collect::<Vec<_>>().join(", ")
}

/// The warning banner above every page.
fn shell_state(ctx: &ctx::Ctx, slice: &str, _: &Value) {
    if !matches!(slice, "connection" | "diagnostics") {
        return;
    }
    let ui = ctx.ui();
    let shell = ui.global::<Shell>();
    let connected = ctx.slice("connection")["connected"] == true;
    let diagnostics = ctx.slice("diagnostics");
    shell.set_offline(!connected);
    shell.set_banner_hint(false);
    if !connected {
        shell.set_hardware_held(false);
        shell.set_banner("".into());
        return;
    }
    let held = diagnostics["hardware_held"] == true;
    shell.set_hardware_held(held);
    shell.set_paused(false);
    if held {
        shell.set_banner(t("startup.held").into());
        return;
    }
    let conflicts: Vec<_> = diagnostics["conflicts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    shell.set_paused(!held && conflicts.contains(&"Paused by you"));
    shell.set_banner(
        match conflicts.as_slice() {
            [] => {
                let names = background(&diagnostics);
                if names.is_empty() || CLOSED.with_borrow(|closed| *closed == names) {
                    String::new()
                } else {
                    shell.set_banner_hint(true);
                    tf("shell.also_running", &[("names", &names)])
                }
            }
            names if names.contains(&"Paused by you") => t("shell.paused"),
            [name] => tf("shell.conflict_one", &[("names", name)]),
            names => tf("shell.conflict_other", &[("names", &names.join(", "))]),
        }
        .into(),
    );
}
