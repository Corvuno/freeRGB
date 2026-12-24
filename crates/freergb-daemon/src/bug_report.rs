//! `diagnostics.bug_report`: everything a bug report needs, with personal data
//! removed. It only returns text; the user reads it and sends it themselves.

use crate::redact::Redactor;
use crate::{lock, logbuf, SharedEngine};
use freergb_modules::setup::Status;
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};

const ISSUES: &str = "https://github.com/leotrax3d/freeRGB/issues/new";
/// Longer links are cut off or refused by browsers and GitHub.
const MAX_URL: usize = 7000;
const PROMPT: &str = "## What happened?\n\n\n## What did you expect?\n\n\n";

fn system() -> String {
    let name = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_owned())
        });
    format!(
        "{} {}{}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        name.map_or_else(String::new, |n| format!(", {n}"))
    )
}

fn redactor(engine: &mut crate::engine::Engine, modules: Vec<String>) -> Redactor {
    let mut r = Redactor::new(modules);
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    for name in ["USER", "USERNAME", "LOGNAME"] {
        let user = env(name);
        // `root` is nobody's name and appears in ordinary words of a log.
        if user != "root" {
            r.hide(&user, "<user>");
        }
    }
    for home in [env("HOME"), env("USERPROFILE")] {
        if let Some(folder) = home.rsplit(['/', '\\']).next().filter(|f| *f != "root") {
            r.hide(folder, "<user>");
        }
    }
    r.hide(&env("COMPUTERNAME"), "<computer>");
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    r.hide(&hostname, "<computer>");
    for device in engine.devices() {
        if let Some(serial) = &device.info.serial {
            r.hide(serial, "<serial>");
        }
        // Network lights are named by the user.
        if device.info.id.0.starts_with("net:") {
            r.hide(&device.info.name, "<network light>");
        }
    }
    let names = engine
        .cooling_profiles
        .names()
        .into_iter()
        .chain(
            engine
                .profiles_dir()
                .and_then(|d| crate::profiles::list(d).ok())
                .unwrap_or_default(),
        )
        .chain(
            engine
                .layouts_dir()
                .and_then(|d| crate::layouts::list(&d).ok())
                .unwrap_or_default(),
        );
    let effects = engine
        .custom_effects_dir()
        .and_then(|d| crate::custom_effects::list(&d).ok())
        .unwrap_or_default();
    let macros = engine
        .controls
        .call("macros.list", &Value::Null)
        .ok()
        .and_then(|m| Some(m.as_object()?.keys().cloned().collect::<Vec<_>>()))
        .unwrap_or_default();
    for name in names
        .collect::<Vec<_>>()
        .into_iter()
        .chain(effects)
        .chain(macros)
    {
        r.hide(&name, "<name>");
    }
    r
}

/// The end of the installer's log next to the program files, if this is an
/// installation.
fn installer_log() -> Option<String> {
    let path = std::env::current_exe().ok()?.parent()?.join("setup.log");
    let mut file = std::fs::File::open(path).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(4096);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(4096).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // A cut first line could hide part of a name from the redaction.
    Some(match text.split_once('\n') {
        Some((_, rest)) if start > 0 => rest.to_owned(),
        _ => text.into_owned(),
    })
}

/// Setup wizard, module catalogue and every device that did not come up.
fn setup(engine: &crate::engine::Engine, status: Option<&Status>, r: &Redactor) -> String {
    let mut text = String::from("\n## Setup\n");
    match installer_log() {
        Some(result) => {
            for line in result.lines() {
                text.push_str(&format!("- installer: {}\n", r.line(line)));
            }
        }
        None => text.push_str("- installer: no result recorded\n"),
    }
    let wizard = engine.onboarding.view();
    text.push_str(&format!(
        "- wizard completed: {}, safety notice accepted: {}\n",
        wizard["completed"], wizard["safety_acknowledged"]
    ));
    let Some(status) = status else {
        text.push_str("- hardware modules: off\n");
        return text;
    };
    let message = status.catalog.message.as_deref().unwrap_or_default();
    text.push_str(&format!(
        "- module catalogue: {} {}\n",
        status.catalog.state,
        r.line(message)
    ));
    for card in &status.cards {
        let phase = json!(card.phase);
        text.push_str(&format!(
            "- device setup: {}: {}",
            r.line(&card.name),
            phase.as_str().unwrap_or("?")
        ));
        if let Some(error) = &card.error {
            text.push_str(&format!(" ({}: {})", error.code, r.line(&error.message)));
        }
        text.push('\n');
    }
    text
}

/// State of a Windows service, such as the fan driver.
fn service(name: &str) -> &'static str {
    if !cfg!(windows) {
        return "not on this system";
    }
    let mut command = std::process::Command::new("sc.exe");
    command.args(["query", name]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(output) = command.output() else {
        return "unknown";
    };
    // 1060: no such service.
    if output.status.code() == Some(1060) {
        return "not installed";
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    ["RUNNING", "STOPPED", "START_PENDING", "STOP_PENDING"]
        .into_iter()
        .find(|state| text.contains(state))
        .unwrap_or("unknown")
}

/// What Setup and the protected service left on disk. The names are those of
/// `install-mainboard.ps1` and `HardwareStartGuard.cs`.
#[cfg_attr(not(windows), allow(dead_code))]
fn mainboard_files(app: &std::path::Path, protected: &std::path::Path) -> String {
    let size = |path: std::path::PathBuf| std::fs::metadata(path).map(|m| m.len()).ok();
    let helper = size(app.join("freergb-mainboard.exe"));
    let installed = size(
        protected
            .join("MainboardBroker")
            .join("freergb-mainboard.exe"),
    );
    let service = match (helper, installed) {
        (_, None) => "missing",
        (a, b) if a == b => "same as the app's",
        _ => "from another version",
    };
    let guard = if protected.join("mainboard-start-blocked.json").exists() {
        "blocked, Windows went down right after an earlier start"
    } else {
        "open"
    };
    format!(
        "- setup finished: {}, service program: {service}, start guard: {guard}\n",
        freergb_client::mainboard::installed_library(app).is_some()
    )
}

/// Motherboard service, driver, and what became of the fans.
fn motherboard(engine: &mut crate::engine::Engine, r: &Redactor) -> String {
    let provider = engine.mainboard.summary();
    let channels = engine.mainboard.channels();
    let held = engine.diagnostics().hardware_held;
    let background = engine.background.view();
    let mut text = String::from("\n## Motherboard and fans\n");
    if let Some(board) = &provider.board {
        text.push_str(&format!(
            "- board: {} {}, BIOS {}\n",
            board.manufacturer, board.product, board.bios_version
        ));
    }
    text.push_str(&format!(
        "- provider: {} ({})\n",
        provider.status,
        r.line(&provider.message)
    ));
    if cfg!(windows) {
        text.push_str(&format!("- PawnIO driver: {}\n", service("PawnIO")));
        text.push_str(&format!(
            "- freeRGB service: {}, helper: {}, status file: {}\n",
            service("freeRGBMainboard"),
            background["available"],
            !background["service"].is_null()
        ));
    }
    #[cfg(windows)]
    if let (Ok(exe), Some(programs)) = (std::env::current_exe(), std::env::var_os("ProgramFiles")) {
        if let Some(app) = exe.parent() {
            let protected = std::path::PathBuf::from(programs).join("freeRGB");
            text.push_str(&mainboard_files(app, &protected));
        }
    }
    for sensor in engine.mainboard.ignored() {
        text.push_str(&format!(
            "- impossible value ignored: {}\n",
            r.line(&sensor)
        ));
    }
    if engine.hwmon.started() {
        let hwmon = engine.hwmon.summary();
        text.push_str(&format!(
            "- hwmon: {} ({})\n",
            hwmon.status,
            r.line(&hwmon.message)
        ));
    }
    let fans = channels.iter().filter(|c| c.kind == "control").count();
    let usable = channels
        .iter()
        .filter(|c| c.kind == "control" && c.control_available)
        .count();
    text.push_str(&format!(
        "- channels: {}, fan outputs: {fans}, controllable: {usable}\n",
        channels.len()
    ));
    if fans == 0 {
        let why = if held {
            "hardware access is held back after a crash at start".to_owned()
        } else if provider.status != "ready" {
            format!("motherboard provider is {}", provider.status)
        } else {
            "the board's sensor chip reports no fan output".to_owned()
        };
        text.push_str(&format!("- no fans listed because: {why}\n"));
    }
    for channel in channels.iter().filter(|c| c.kind == "control") {
        text.push_str(&format!(
            "- {}: controllable {}, support {}\n",
            r.line(&channel.sensor_id.replace('/', " ")),
            channel.control_available,
            channel.support.as_ref().map_or("unknown", |s| &s.tier)
        ));
    }
    text
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The issue link with as many of the newest log lines as fit.
fn link(title: &str, facts: &str, log: &[String]) -> String {
    let url = |count: usize| {
        let lines = log[log.len() - count..].join("\n");
        let body = format!("{PROMPT}{facts}\n## Log\n```\n{lines}\n```\n");
        format!("{ISSUES}?title={}&body={}", encode(title), encode(&body))
    };
    let mut count = log.len();
    while count > 0 && url(count).len() > MAX_URL {
        count -= 1;
    }
    let mut link = url(count);
    // Very many devices can fill the link without any log.
    link.truncate(MAX_URL);
    if let Some(at) = link.rfind('%').filter(|at| at + 3 > link.len()) {
        link.truncate(at);
    }
    link
}

pub fn create(engine: &SharedEngine) -> Value {
    let manager = lock(engine).modules.clone();
    let status = manager.map(|m| m.status());
    let modules = status
        .as_ref()
        .map(|s| s.installed.clone())
        .unwrap_or_default();
    let mut engine = lock(engine);
    let r = redactor(&mut engine, modules.iter().map(|m| m.id.clone()).collect());

    let version = env!("CARGO_PKG_VERSION");
    let mut facts = format!(
        "## System\n- freeRGB {version}\n- {}\n\n## Devices\n",
        r.line(&system())
    );
    let devices = engine.devices();
    if devices.is_empty() {
        facts.push_str("- none\n");
    }
    for device in &devices {
        let info = &device.info;
        // The name of a network light is the user's own text.
        let name = if info.id.0.starts_with("net:") {
            "Network light"
        } else {
            &info.name
        };
        let status = match device.status {
            freergb_device_api::DeviceStatus::Connected => "connected",
            freergb_device_api::DeviceStatus::Disconnected => "disconnected",
            freergb_device_api::DeviceStatus::Faulted(_) => "faulted",
        };
        facts.push_str(&format!(
            "- {} ({}), {status}, {} LEDs, `{}`\n",
            r.line(name),
            r.line(&info.vendor),
            device.leds,
            r.device_id(&info.id.0),
        ));
        if let Some(error) = &device.last_error {
            facts.push_str(&format!("  - error: {}\n", r.line(error)));
        }
    }
    facts.push_str("\n## Modules\n");
    if modules.is_empty() {
        facts.push_str("- none\n");
    }
    for module in &modules {
        facts.push_str(&format!("- {} {}\n", module.id, module.version));
    }

    facts.push_str(&setup(&engine, status.as_ref(), &r));
    facts.push_str(&motherboard(&mut engine, &r));

    let log: Vec<_> = logbuf::lines().iter().map(|l| r.line(l)).collect();
    let title = format!("Bug report (freeRGB {version}, {})", std::env::consts::OS);
    let url = link(&title, &facts, &log);
    let text = format!("{facts}\n## Log\n{}\n", log.join("\n"));
    json!({"title": title, "text": text, "url": url})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use freergb_core::{LedLayout, Rgb};
    use freergb_device_api::VirtualDevice;
    use std::sync::{Arc, Mutex};

    #[test]
    fn report_lists_devices_and_log_without_addresses() {
        let mut engine = Engine::new(freergb_effects::EffectSpec::Solid { color: Rgb::RED }, 30);
        engine.add_device(Box::new(VirtualDevice::new(
            "Desk strip",
            LedLayout::strip(3),
        )));
        logbuf::push("WARN lamp 10.1.2.3 did not answer");
        let report = create(&Arc::new(Mutex::new(engine)));
        let text = report["text"].as_str().unwrap();
        assert!(
            text.contains("3 LEDs") && text.contains("lamp <address>"),
            "{text}"
        );
        assert!(!text.contains("10.1.2.3"));
        assert!(
            text.contains("## Setup") && text.contains("no fans listed because"),
            "{text}"
        );
        assert!(report["url"].as_str().unwrap().starts_with(ISSUES));
    }

    #[test]
    fn files_of_motherboard_support_tell_how_far_setup_got() {
        let root = std::env::temp_dir().join(format!("frgb-report-{}", std::process::id()));
        let (app, protected) = (root.join("app"), root.join("protected"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(protected.join("MainboardBroker")).unwrap();
        std::fs::write(app.join("freergb-mainboard.exe"), "new").unwrap();
        let text = mainboard_files(&app, &protected);
        assert!(text.contains("finished: false") && text.contains("missing"));
        std::fs::write(
            protected.join("MainboardBroker/freergb-mainboard.exe"),
            "older",
        )
        .unwrap();
        std::fs::write(protected.join("mainboard-start-blocked.json"), "").unwrap();
        let text = mainboard_files(&app, &protected);
        assert!(text.contains("another version") && text.contains("blocked"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn links_stay_short_and_keep_the_newest_lines() {
        let log: Vec<_> = (0..500).map(|i| format!("line number {i}")).collect();
        let url = link("t", "facts", &log);
        assert!(url.len() <= MAX_URL);
        assert!(url.contains("number%20499") && !url.contains("number%200%0A"));
        assert!(link("t", &"ä".repeat(5000), &[]).len() <= MAX_URL);
    }
}
