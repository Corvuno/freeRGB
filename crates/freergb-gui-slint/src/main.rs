//! freeRGB GUI in Slint with a shadcn/ui look. Holds no device logic: every
//! action is a call to freergbd, made off the UI thread (see `ctx`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod automation;
mod cooling;
mod ctx;
mod devices;
mod file_dialog;
mod headers;
mod i18n;
mod keyboard;
mod layout_file;
mod lighting;
mod live;
mod macros;
mod marketplace;
mod matching;
mod models;
mod monitoring;
mod onboarding;
mod portable;
mod prefs;
mod profiles;
mod scene;
mod screen;
mod sensors;
mod settings;
mod startup;
mod strips;
mod targets;

#[allow(unsafe_code, clippy::all)]
mod ui {
    slint::include_modules!();
}

use i18n::{t, tf};
use serde_json::Value;
use slint::ComponentHandle;
use ui::{AppWindow, ColorCode, Shell, Tr};

fn main() -> std::process::ExitCode {
    if portable::handed_over() {
        return std::process::ExitCode::SUCCESS;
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
    devices::init(&ctx);
    strips::init(&ctx);
    profiles::init(&ctx);
    headers::init(&ctx);
    matching::init(&ctx);
    keyboard::init(&ctx);
    onboarding::init(&ctx);
    screen::init(&ctx);
    macros::init(&ctx);
    automation::init(&ctx);
    marketplace::init(&ctx);
    cooling::init(&ctx);
    monitoring::init(&ctx);
    ctx.on_slice(shell_state);

    let shell = ui.global::<Shell>();
    let c = ctx.clone();
    shell.on_allow_hardware(move || c.act("startup.allow_hardware", serde_json::Value::Null, ""));
    let c = ctx.clone();
    shell.on_close_banner(move || {
        CLOSED.with_borrow_mut(|closed| *closed = background(&c.slice("diagnostics")));
        shell_state(&c, "diagnostics", &Value::Null);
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
