//! Pure installer policy (ported from the former Inno Setup scripts
//! `installer-policy.iss` and `competitors-model.iss`), unit tested on all
//! platforms.
#![cfg_attr(not(windows), allow(dead_code))]

/// Explicit consent flag for motherboard components in silent installs.
pub fn is_mainboard_opt_in(arg: &str) -> bool {
    arg.eq_ignore_ascii_case("/WITHMAINBOARD") || arg.eq_ignore_ascii_case("--with-mainboard")
}

/// Passed to the elevated restart, so a wrong check can never loop.
pub const ELEVATED_FLAG: &str = "--elevated";

/// High or system integrity in the output of `whoami /groups`.
pub fn is_elevated_token(groups: &str) -> bool {
    groups.contains("S-1-16-12288") || groups.contains("S-1-16-16384")
}

/// Value data from the output of `reg query <key> /v <value>`.
pub fn reg_value(output: &str, value: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(value)?;
        let rest = rest.strip_prefix("    REG_")?;
        let (_, data) = rest.split_once("    ")?;
        Some(data.trim().to_string())
    })
}

/// Percent and text of a `PROGRESS:<percent>:<text>` line. Windows PowerShell
/// writes in the console code page, so the line need not be valid UTF-8.
pub fn progress(line: &[u8]) -> Option<(f32, String)> {
    let line = String::from_utf8_lossy(line);
    let (percent, text) = line.trim_end().strip_prefix("PROGRESS:")?.split_once(':')?;
    let percent: f32 = percent.trim().parse().unwrap_or(0.0);
    Some((percent.clamp(0.0, 100.0), text.to_owned()))
}

/// What this setup does with the installation it found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Repair,
    Downgrade,
}

pub fn action(installed: Option<&str>, own: &str) -> Action {
    let Some(installed) = installed else {
        return Action::Install;
    };
    match (
        semver::Version::parse(installed),
        semver::Version::parse(own),
    ) {
        (Ok(old), Ok(new)) if old == new => Action::Repair,
        (Ok(old), Ok(new)) if old > new => Action::Downgrade,
        _ => Action::Update,
    }
}

/// The service may be deleted without its own maintenance tool only when it
/// cannot have touched the fans since Windows started: in safe mode, or when an
/// earlier attempt disabled it before the last restart.
pub fn may_force_removal(safe_mode: bool, disabled_at: Option<&str>, boot: Option<&str>) -> bool {
    safe_mode || matches!((disabled_at, boot), (Some(then), Some(now)) if then != now)
}

/// Only machine-wide (HKLM) uninstall entries may run from elevated setup.
pub fn machine_uninstaller(hive: &str) -> bool {
    hive.eq_ignore_ascii_case("HKLM")
}

/// Known RGB products that conflict with freeRGB, by Windows app entry.
pub fn product_family(name: &str, publisher: &str) -> Option<&'static str> {
    let name = name.trim().to_lowercase();
    let publisher = publisher.to_lowercase();
    let by = |vendor: &[&str]| publisher.is_empty() || vendor.iter().any(|v| publisher.contains(v));
    if (name.starts_with("signalrgb") || name.starts_with("signal rgb"))
        && by(&["whirlwind", "signalrgb"])
    {
        Some("SignalRGB")
    } else if (name.starts_with("razer synapse")
        || name.starts_with("razer chroma")
        || name == "razer central")
        && by(&["razer"])
    {
        Some("Razer")
    } else if (name.starts_with("corsair icue") || name.starts_with("icue ") || name == "icue")
        && by(&["corsair"])
    {
        Some("Corsair iCUE")
    } else if name == "openrgb" || name.starts_with("openrgb ") {
        Some("OpenRGB")
    } else if name == "logitech g hub" && by(&["logitech"]) {
        Some("Logitech G HUB")
    } else {
        None
    }
}

/// Splits a registered UninstallString into an absolute .exe and arguments.
/// Refuses shells, script hosts, relative paths and ambiguous unquoted paths.
pub fn split_uninstaller(command: &str, system_dir: &str) -> Option<(String, String)> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let (mut file, mut params) = if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        let after = &rest[end + 1..];
        if !after.is_empty() && !after.starts_with(' ') {
            return None;
        }
        (rest[..end].to_string(), after.trim().to_string())
    } else {
        let p = command.to_lowercase().find(".exe")?;
        let after = &command[p + 4..];
        if !after.is_empty() && !after.starts_with(' ') {
            return None;
        }
        let file = &command[..p + 4];
        if file.contains(' ') {
            return None;
        }
        (file.to_string(), after.trim().to_string())
    };
    if !file.to_lowercase().ends_with(".exe") {
        return None;
    }
    if file.eq_ignore_ascii_case("msiexec.exe") {
        file = format!("{system_dir}\\msiexec.exe");
    }
    let absolute = file.len() >= 3 && (&file[1..3] == ":\\" || file.starts_with("\\\\"));
    if !absolute {
        return None;
    }
    let base = file.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    if [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "rundll32.exe",
        "wscript.exe",
        "cscript.exe",
    ]
    .contains(&base.as_str())
    {
        return None;
    }
    if base == "msiexec.exe" && params.len() >= 2 && params[..2].eq_ignore_ascii_case("/I") {
        params = format!("/X{}", &params[2..]);
    }
    Some((file, params))
}

/// PawnIO's documented switch for "no UI, even on error".
pub fn silent(params: &str) -> String {
    if params.split_whitespace().any(|p| p == "-silent") {
        params.to_string()
    } else {
        format!("{params} -silent").trim().to_string()
    }
}

/// Motherboard support was chosen earlier but is not finished: a restart came
/// first or a step failed. Running Setup again should then go on with it.
pub fn mainboard_unfinished(result: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(result.trim_start_matches('\u{feff}'))
        .is_ok_and(|v| matches!(v["status"].as_str(), Some("restart_required" | "failed")))
}

/// Text key and technical message for a failed `mainboard-install-result.json`.
pub fn mainboard_failure(result: &str) -> (&'static str, String) {
    let result: serde_json::Value =
        serde_json::from_str(result.trim_start_matches('\u{feff}')).unwrap_or_default();
    let key = match result["step"].as_str() {
        Some("download") => "notice.mainboard_download",
        Some("dotnet") => "notice.mainboard_dotnet",
        Some("driver") => "notice.mainboard_driver",
        Some("runtime") => "notice.mainboard_runtime",
        Some("service") => "notice.mainboard_service",
        Some("account") => "notice.mainboard_account",
        _ => "notice.mainboard_failed",
    };
    let message = result["message"].as_str().unwrap_or("no result file");
    (key, message.to_string())
}

/// Inno-compatible command line (`/VERYSILENT /DIR="…" /TASKS=a,b /LOG="…"`).
#[derive(Default, Debug, PartialEq)]
pub struct Cli {
    pub uninstall: bool,
    pub silent: bool,
    pub dir: Option<String>,
    pub tasks: Option<Vec<String>>,
    pub log: Option<String>,
    pub with_mainboard: bool,
    /// Only set up motherboard support of this installation, without a window.
    pub only_mainboard: bool,
    pub remove_data: bool,
    pub elevated: bool,
}

pub fn parse_cli(args: &[String]) -> Cli {
    let mut cli = Cli::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let value = |prefix: &str| -> Option<String> {
            (a.len() > prefix.len() && a[..prefix.len()].eq_ignore_ascii_case(prefix))
                .then(|| a[prefix.len()..].trim_matches('"').to_string())
        };
        let upper = a.to_ascii_uppercase();
        match upper.as_str() {
            "--UNINSTALL" | "/UNINSTALL" => cli.uninstall = true,
            "/SILENT" | "/VERYSILENT" | "--SILENT" => cli.silent = true,
            "/SUPPRESSMSGBOXES" | "/NORESTART" | "/SP-" => {}
            "/REMOVEDATA" | "--REMOVE-DATA" => cli.remove_data = true,
            "/MAINBOARD" => cli.only_mainboard = true,
            "--ELEVATED" => cli.elevated = true,
            "--DIR" => {
                i += 1;
                cli.dir = args.get(i).cloned();
            }
            _ if is_mainboard_opt_in(a) => cli.with_mainboard = true,
            _ => {
                if let Some(v) = value("/DIR=") {
                    cli.dir = Some(v);
                } else if let Some(v) = value("/LOG=") {
                    cli.log = Some(v);
                } else if let Some(v) = value("/TASKS=") {
                    cli.tasks = Some(
                        v.split(',')
                            .map(|t| t.trim().to_lowercase())
                            .filter(|t| !t.is_empty())
                            .collect(),
                    );
                }
            }
        }
        i += 1;
    }
    cli
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_survives_text_in_another_code_page() {
        // "geprüft" as code page 850 writes it, between two steps.
        let output = b"PROGRESS:5:Checking\r\nwerden gepr\x81ft\r\nPROGRESS:15:Verifying\r\n";
        let steps: Vec<_> = output.split(|b| *b == b'\n').filter_map(progress).collect();
        assert_eq!(
            steps,
            [(5.0, "Checking".into()), (15.0, "Verifying".into())]
        );
    }

    #[test]
    fn chooses_the_action_by_version() {
        assert_eq!(action(None, "0.1.0-beta.9"), Action::Install);
        assert_eq!(
            action(Some("0.1.0-beta.9"), "0.1.0-beta.10"),
            Action::Update
        );
        assert_eq!(action(Some("0.1.0"), "0.1.0"), Action::Repair);
        assert_eq!(action(Some("0.1.0"), "0.1.0-beta.9"), Action::Downgrade);
        assert_eq!(action(Some(""), "0.1.0"), Action::Update);
    }

    #[test]
    fn unfinished_motherboard_support_is_continued() {
        assert!(mainboard_unfinished(
            r#"{"version":1,"status":"restart_required"}"#
        ));
        assert!(mainboard_unfinished("\u{feff}{\"status\":  \"failed\"}"));
        assert!(!mainboard_unfinished(r#"{"status":"prepared"}"#));
        assert!(!mainboard_unfinished("broken"));
    }

    #[test]
    fn the_app_can_ask_for_motherboard_support_alone() {
        let cli = parse_cli(&["/MAINBOARD".into()]);
        assert!(cli.only_mainboard && !cli.with_mainboard && !cli.uninstall);
        assert!(!parse_cli(&["/WITHMAINBOARD".into()]).only_mainboard);
    }

    #[test]
    fn a_failed_step_has_its_own_message() {
        let (key, message) =
            mainboard_failure(r#"{"status":"failed","step":"driver","message":"code 5"}"#);
        assert_eq!(
            (key, message.as_str()),
            ("notice.mainboard_driver", "code 5")
        );
        let failed = |step: &str| mainboard_failure(&format!(r#"{{"step":"{step}"}}"#)).0;
        assert_eq!(failed("download"), "notice.mainboard_download");
        for step in ["dotnet", "runtime", "service", "account"] {
            assert_eq!(failed(step), format!("notice.mainboard_{step}"));
        }
        assert_eq!(failed("check"), "notice.mainboard_failed");
        assert_eq!(mainboard_failure("").0, "notice.mainboard_failed");
    }

    #[test]
    fn the_driver_is_removed_without_a_window() {
        assert_eq!(silent("-uninstall"), "-uninstall -silent");
        assert_eq!(silent("-uninstall -silent"), "-uninstall -silent");
        assert_eq!(silent(""), "-silent");
    }

    #[test]
    fn service_is_forced_out_only_after_a_restart_or_in_safe_mode() {
        assert!(may_force_removal(true, None, None));
        assert!(!may_force_removal(false, None, Some("202612221900")));
        assert!(!may_force_removal(
            false,
            Some("202612221900"),
            Some("202612221900")
        ));
        assert!(!may_force_removal(false, Some("202612221900"), None));
        assert!(may_force_removal(
            false,
            Some("202612221900"),
            Some("202612222000")
        ));
    }

    #[test]
    fn reads_windows_tool_output() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\Software\\X\r\n    InstallLocation    REG_SZ    C:\\Program Files\\freeRGB\\\r\n\r\n";
        assert_eq!(
            reg_value(out, "InstallLocation").as_deref(),
            Some("C:\\Program Files\\freeRGB\\")
        );
        assert_eq!(reg_value(out, "Install"), None);
        assert!(is_elevated_token(
            "\"High\",\"Label\",\"S-1-16-12288\",\"\""
        ));
        assert!(!is_elevated_token(
            "\"Medium\",\"Label\",\"S-1-16-8192\",\"\""
        ));
    }

    #[test]
    fn mainboard_opt_in_is_exact() {
        assert!(is_mainboard_opt_in("/WITHMAINBOARD") && is_mainboard_opt_in("/withmainboard"));
        assert!(
            !is_mainboard_opt_in("/WITHMAINBOARD=0") && !is_mainboard_opt_in("/WITHOUTMAINBOARD")
        );
        assert!(
            !is_mainboard_opt_in("/DIR=C:\\WITHMAINBOARD\\test")
                && !is_mainboard_opt_in("/WITHMAINBOARDEVIL")
        );
    }

    #[test]
    fn only_machine_uninstallers_elevate() {
        assert!(machine_uninstaller("HKLM"));
        assert!(!machine_uninstaller("HKCU"));
    }

    #[test]
    fn product_detection() {
        assert_eq!(
            product_family("SignalRgb 2.5", "WhirlwindFX"),
            Some("SignalRGB")
        );
        assert_eq!(
            product_family("CORSAIR iCUE 5 Software", "Corsair"),
            Some("Corsair iCUE")
        );
        assert_eq!(product_family("Razer Synapse", "Razer Inc."), Some("Razer"));
        assert_eq!(product_family("Razer Mouse Driver", "Razer"), None);
        assert_eq!(product_family("Razer Synapse", "Unrelated Publisher"), None);
        assert_eq!(product_family("Unrelated application", ""), None);
    }

    #[test]
    fn uninstaller_parsing() {
        let sys = "C:\\Windows\\System32";
        assert_eq!(
            split_uninstaller(
                "\"C:\\Program Files\\Vendor\\uninstall.exe\" /uninstall",
                sys
            ),
            Some((
                "C:\\Program Files\\Vendor\\uninstall.exe".into(),
                "/uninstall".into()
            ))
        );
        assert_eq!(
            split_uninstaller("MsiExec.exe /I{1234}", sys),
            Some((
                "C:\\Windows\\System32\\msiexec.exe".into(),
                "/X{1234}".into()
            ))
        );
        assert_eq!(
            split_uninstaller("C:\\Program Files\\Vendor\\uninstall.exe /x", sys),
            None
        );
        assert_eq!(
            split_uninstaller("\"C:\\Windows\\System32\\cmd.exe\" /c anything", sys),
            None
        );
        assert_eq!(split_uninstaller("\"C:\\Vendor\\uninstall.exe", sys), None);
        assert_eq!(split_uninstaller("uninstall.exe", sys), None);
        assert_eq!(split_uninstaller("cleanup.ps1", sys), None);
    }

    #[test]
    fn inno_compatible_cli() {
        let args: Vec<String> = [
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/DIR=\"C:\\a b\"",
            "/TASKS=desktopicon",
            "/LOG=\"x.log\"",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let cli = parse_cli(&args);
        assert!(cli.silent && !cli.with_mainboard);
        assert_eq!(cli.dir.as_deref(), Some("C:\\a b"));
        assert_eq!(cli.tasks, Some(vec!["desktopicon".to_string()]));
        assert_eq!(cli.log.as_deref(), Some("x.log"));
    }
}
