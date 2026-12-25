//! Motherboard fans: what the protected service on Windows reads, or why there
//! is nothing to read and the way to set it up. On Windows that is Setup's job;
//! this side only starts it and shows how it ended. On Linux the kernel has the
//! drivers, but nobody loads them.

use super::fans::pick_control;
use super::{Shared, State};
use crate::access::{self, Driver};
use crate::ctx::{on_ui, Ctx};
use crate::i18n::{t, tf};
use crate::models::set_model;
use crate::service::sibling;
use crate::ui::{Access, Board, BoardFan};
use serde_json::Value;
use slint::{ComponentHandle, Model};
use std::path::Path;

/// How the last run of Setup from this page ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Setup {
    #[default]
    None,
    Running,
    Restart,
    Failed(String),
}

#[derive(Debug, Default, PartialEq)]
struct Fan {
    name: String,
    control: String,
    rpm: String,
    speed: Option<f64>,
    duty: Option<f64>,
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// One entry per motherboard header. A control and a speed belong together if
/// the user assigned them, otherwise if the chip gives both the same name.
/// Connected fans come first. Graphics card fans are not motherboard headers.
fn fans(channels: &Value, bindings: &Value) -> Vec<Fan> {
    let board = |kind: &'static str| {
        items(channels).filter(move |c| {
            c["provider"] == "mainboard.lhm"
                && c["kind"] == kind
                && c["reading"]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("/lpc/"))
        })
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut used = Vec::new();
    let mut fans: Vec<Fan> = board("control")
        .map(|control| {
            let bound = items(&bindings["config"]["bindings"]).find(|b| {
                b["control_id"] == control["id"] || b["control_id"] == control["reading"]["id"]
            });
            let speed = board("fan").find(|fan| match bound.map(|b| &b["tachometer_id"]) {
                Some(id) if !id.is_null() => *id == fan["id"] || *id == fan["reading"]["id"],
                _ => fan["device_id"] == control["device_id"] && fan["name"] == control["name"],
            });
            used.extend(speed.map(|fan| &fan["id"]));
            Fan {
                name: bound
                    .and_then(|b| b["header"].as_str())
                    .filter(|name| !name.trim().is_empty())
                    .map_or_else(|| text(&control["name"]), str::to_owned),
                control: text(&control["reading"]["id"]),
                rpm: speed
                    .map(|fan| text(&fan["reading"]["id"]))
                    .unwrap_or_default(),
                speed: speed.and_then(|fan| fan["reading"]["value"].as_f64()),
                duty: control["reading"]["value"].as_f64(),
            }
        })
        .collect();
    fans.extend(
        board("fan")
            .filter(|fan| !used.contains(&&fan["id"]))
            .map(|fan| Fan {
                name: text(&fan["name"]),
                rpm: text(&fan["reading"]["id"]),
                speed: fan["reading"]["value"].as_f64(),
                ..Fan::default()
            }),
    );
    fans.sort_by_key(|fan| !fan.speed.is_some_and(|speed| speed > 0.0));
    fans
}

fn detail(fan: &Fan) -> String {
    let speed = fan.speed.map(|speed| format!("{speed:.0} RPM"));
    let duty = fan.duty.map(|duty| format!("{duty:.0} %"));
    speed
        .into_iter()
        .chain(duty)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Text and whether Setup can help, for the daemon's reason.
fn explain(reason: &str) -> Option<(&'static str, bool)> {
    Some(match reason {
        "not_set_up" => ("cooling.board.notSetUp", true),
        "waiting" => ("cooling.board.waiting", false),
        "portable" => ("cooling.board.laptop", false),
        "blocked" => ("cooling.board.blocked", true),
        "no_channels" => (
            "cooling.fanOverview.noControllableMotherboardFanHeadersWereFound",
            false,
        ),
        "library" | "driver" | "service" | "error" => ("cooling.board.noAnswer", true),
        _ => return None,
    })
}

/// The part that failed, by the name it has everywhere.
fn part(step: &str) -> &'static str {
    match step {
        "download" => "Download",
        "dotnet" => ".NET Framework 4.8",
        "driver" => "PawnIO",
        "runtime" => "LibreHardwareMonitor",
        "service" => "freeRGBMainboard",
        "account" => "Windows",
        _ => "freeRGB Setup",
    }
}

fn failure(result: &str, log: &str) -> String {
    let result: Value =
        serde_json::from_str(result.trim_start_matches('\u{feff}')).unwrap_or_default();
    match result["step"].as_str().unwrap_or_default() {
        "portable" => t("cooling.board.laptop"),
        step => tf(
            "cooling.board.failed",
            &[("part", part(step)), ("file", log)],
        ),
    }
}

pub fn show(ctx: &Ctx, state: &State) {
    let ui = ctx.ui();
    let g = ui.global::<Board>();
    let kernel = ctx.slice("hwmon")["started"] == true;
    let id = if kernel {
        "mainboard.hwmon"
    } else {
        "mainboard.lhm"
    };
    let provider = items(&ctx.slice("providers"))
        .find(|p| p["id"] == id)
        .cloned()
        .unwrap_or_default();
    let rows: Vec<_> = fans(
        &ctx.slice("cooling_channels"),
        &ctx.slice("cooling_bindings"),
    )
    .into_iter()
    .map(|fan| BoardFan {
        detail: detail(&fan).into(),
        name: fan.name.into(),
        still: !fan.speed.is_some_and(|speed| speed > 0.0),
        selected: !fan.control.is_empty() && fan.control == state.pick.control,
        control: fan.control.into(),
        rpm: fan.rpm.into(),
    })
    .collect();
    let reason = match provider["reason"].as_str().unwrap_or_default() {
        // The chip answers, but it has nothing that looks like a fan.
        "" if !kernel && provider["status"] == "ready" && rows.is_empty() => "no_channels",
        reason => reason,
    };
    set_model(&g.get_fans(), rows, |m| g.set_fans(m));

    let explained = explain(reason);
    let (text, bad) = match (&state.setup, explained) {
        (_, None) => (String::new(), false),
        (Setup::Restart, _) => (t("cooling.board.restart"), false),
        (Setup::Failed(text), _) => (text.clone(), true),
        (_, Some((key, _))) => (t(key), !matches!(reason, "not_set_up" | "waiting")),
    };
    g.set_reason(text.into());
    g.set_bad(bad);
    // What exactly does not answer, for a report.
    let technical = matches!(reason, "library" | "driver" | "service" | "error");
    let message = provider["message"].as_str().filter(|_| technical);
    g.set_message(message.unwrap_or_default().into());
    g.set_busy(state.setup == Setup::Running);
    g.set_can_set_up(
        state.setup != Setup::Restart
            && explained.is_some_and(|(_, helps)| helps)
            && if kernel {
                ui.global::<Access>().get_available()
            } else {
                sibling("unins000").is_some()
            },
    );
}

/// Runs the installed Setup for the motherboard part alone and waits for it.
/// Windows asks for permission first; declining changes nothing.
fn run_setup(program: &Path) -> Setup {
    let folder = program.parent().unwrap_or(program);
    let mut command = std::process::Command::new("powershell");
    command
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command"])
        .arg(
            "try { $p = Start-Process -FilePath $env:FREERGB_SETUP -Verb RunAs -Wait -PassThru \
             -ArgumentList '/MAINBOARD','--elevated' -ErrorAction Stop } catch { exit 1223 }; \
             exit $p.ExitCode",
        )
        .env("FREERGB_SETUP", program)
        // Module folders of PowerShell 7 would hide basic commands.
        .env_remove("PSModulePath");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match command.status().ok().and_then(|status| status.code()) {
        Some(0 | 1223) => Setup::None,
        Some(3010) => Setup::Restart,
        _ => {
            let result = std::fs::read_to_string(folder.join("mainboard-install-result.json"));
            let log = folder.join("setup.log").display().to_string();
            Setup::Failed(failure(&result.unwrap_or_default(), &log))
        }
    }
}

fn load_driver() -> Setup {
    let failed = |key| Setup::Failed(t(key));
    match access::load_fan_driver() {
        Driver::Loaded | Driver::Declined => Setup::None,
        Driver::Unknown => failed("cooling.board.noDriver"),
        Driver::Reserved => failed("cooling.board.reserved"),
        Driver::Restart => failed("cooling.board.restartLinux"),
        Driver::Failed(error) => Setup::Failed(tf("access.failed", &[("error", &error)])),
    }
}

pub fn init(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Board>();
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_pick(move |row| {
        let Some(fan) = c.ui().global::<Board>().get_fans().row_data(row as usize) else {
            return;
        };
        let mut s = s.borrow_mut();
        pick_control(&mut s, fan.control.into());
        if s.pick.rpm != fan.rpm.as_str() {
            s.pick.rpm = fan.rpm.into();
            s.pick.confirmed = false;
        }
        super::refresh(&c, &mut s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_set_up(move || {
        let program = sibling("unins000");
        if program.is_none() && !cfg!(target_os = "linux") {
            return;
        }
        if s.borrow().setup == Setup::Running {
            return;
        }
        s.borrow_mut().setup = Setup::Running;
        show(&c, &s.borrow());
        std::thread::spawn(move || {
            let end = program.as_deref().map_or_else(load_driver, run_setup);
            on_ui(move |ctx| {
                let failed = match &end {
                    Setup::Failed(text) => text.as_str(),
                    _ => "",
                };
                let ui = ctx.ui();
                ui.global::<Board>()
                    .invoke_finished(end == Setup::Restart, failed.into());
            });
        });
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_finished(move |restart, failed| {
        let end = match (restart, failed.is_empty()) {
            (true, _) => Setup::Restart,
            (_, false) => Setup::Failed(failed.into()),
            _ => Setup::None,
        };
        // Declined, or finished: then the daemon can connect without a restart.
        if end == Setup::None && !cfg!(target_os = "linux") {
            c.call("cooling.mainboard.enable", Value::Null, |ctx, _| ctx.wake());
        }
        s.borrow_mut().setup = end;
        show(&c, &s.borrow());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn channel(kind: &str, index: u32, name: &str, value: Value) -> Value {
        let id = format!("/lpc/nct6701d/0/{kind}/{index}");
        json!({"provider": "mainboard.lhm", "kind": kind, "name": name, "device_id": "board",
            "id": format!("[\"board\",\"{id}\"]"), "reading": {"id": id, "value": value}})
    }

    #[test]
    fn headers_show_their_speed_and_connected_fans_come_first() {
        let mut gpu = channel("fan", 9, "GPU", json!(1200));
        gpu["reading"]["id"] = json!("/gpu-amd/0/fan/0");
        let channels = json!([
            channel("control", 0, "Fan #1", json!(50)),
            channel("control", 1, "Fan #2", json!(100)),
            channel("fan", 0, "Fan #1", json!(0)),
            channel("fan", 1, "Fan #2", json!(1790.4)),
            channel("fan", 2, "Fan #3", json!(600)),
            gpu,
        ]);
        let rows = fans(&channels, &Value::Null);
        let shown: Vec<_> = rows.iter().map(|f| (f.name.as_str(), detail(f))).collect();
        assert_eq!(
            shown,
            [
                ("Fan #2", "1790 RPM · 100 %".to_owned()),
                ("Fan #3", "600 RPM".to_owned()),
                ("Fan #1", "0 RPM · 50 %".to_owned()),
            ]
        );
        // A fan without a control cannot be picked for one.
        assert_eq!(rows[1].control, "");
    }

    #[test]
    fn the_users_own_assignment_wins() {
        let channels = json!([
            channel("control", 1, "Fan #2", json!(100)),
            channel("fan", 1, "Fan #2", json!(0)),
            channel("fan", 2, "Fan #3", json!(1500)),
        ]);
        let bindings = json!({"config": {"bindings": [{
            "control_id": "/lpc/nct6701d/0/control/1", "tachometer_id": "/lpc/nct6701d/0/fan/2",
            "header": "AIO_PUMP", "role": "pump"}]}});
        let rows = fans(&channels, &bindings);
        assert_eq!(rows[0].name, "AIO_PUMP");
        assert_eq!(rows[0].speed, Some(1500.0));
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_failed_setup_names_the_part_and_the_log() {
        let text = failure("\u{feff}{\"step\":\"driver\"}", "C:\\setup.log");
        assert!(text.contains("PawnIO") && text.contains("C:\\setup.log"));
        assert!(failure("", "x.log").contains("freeRGB Setup"));
    }

    #[test]
    fn setup_is_offered_only_where_it_helps() {
        let helps = |reason| explain(reason).map(|(_, helps)| helps);
        assert_eq!(helps("not_set_up"), Some(true));
        assert_eq!(helps("portable"), Some(false));
        assert_eq!(helps("waiting"), Some(false));
        assert_eq!(helps(""), None);
        assert_eq!(helps("unavailable"), None);
    }
}
