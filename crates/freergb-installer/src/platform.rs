//! Install / uninstall steps for Windows and Linux. Everything runs on a
//! worker thread and reports progress through `report`.
//!
//! Windows behaviour matches the former Inno Setup installer (same uninstall
//! registry key, `unins000.exe`, Start-menu group, `--daemon-only` autostart,
//! motherboard prerequisites through the existing PowerShell scripts), so an
//! upgrade over an Inno installation keeps working.

use crate::i18n::{t, tf};
use crate::payload;
#[cfg(windows)]
use crate::policy;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg_attr(not(windows), allow(dead_code))]
pub const APP_NAME: &str = "freeRGB";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MANIFEST: &str = "install-manifest.txt";
#[cfg(windows)]
pub const UNINSTALLER: &str = "unins000.exe";
#[cfg(not(windows))]
pub const UNINSTALLER: &str = "freergb-uninstall";
/// Payload folder with bundled prerequisites; extracted to a temp cache only.
const PREREQ_DIR: &str = "prerequisites/";

#[cfg(windows)]
const UNINSTALL_KEY: &str =
    "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1";
#[cfg(windows)]
const LEGACY_USER_KEY: &str =
    "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1";
#[cfg(windows)]
const RUN_KEY: &str = "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(windows)]
const SERVICE: &str = "freeRGBMainboard";
#[cfg(windows)]
const DRIVER_KEY: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Services\\PawnIO";
#[cfg(windows)]
const DRIVER_UNINSTALL_KEY: &str =
    "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawnIO";
/// Written when this setup brought PawnIO along, so removal can suggest it.
#[cfg_attr(not(windows), allow(dead_code))]
const DRIVER_MARKER: &str = "pawnio-installed-by-freergb.txt";
/// What this setup did, for the app's problem report.
const SETUP_RESULT: &str = "setup-result.txt";
/// Boot time of the last failed service removal (see `remove_service`).
#[cfg(windows)]
const PENDING_REMOVAL: &str = "mainboard-removal-pending.txt";
#[cfg(windows)]
const SERVICE_KEY: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Services\\freeRGBMainboard";

#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub start_menu: bool,
    pub desktop: bool,
    /// Linux only; Windows always registers the daemon autostart.
    #[cfg_attr(windows, allow(dead_code))]
    pub autostart: bool,
    /// Windows: install motherboard fan/sensor prerequisites. Never on laptops;
    /// an already installed service is updated even when this is off.
    pub mainboard: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub silent: bool,
}

/// An installation found on this computer.
#[derive(Clone, Debug)]
pub struct Existing {
    pub dir: PathBuf,
    pub version: String,
    pub start_menu: bool,
    pub desktop: bool,
    pub mainboard: bool,
}

/// What to remove besides the program itself.
#[derive(Clone, Copy, Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Removal {
    pub silent: bool,
    pub data: bool,
    pub driver: bool,
}

/// Messages shown on the final page (restart needed, partial mainboard setup …).
pub type Notices = Vec<String>;

pub fn default_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
        PathBuf::from(base).join(APP_NAME)
    }
    #[cfg(not(windows))]
    {
        if is_root() {
            PathBuf::from("/opt/freergb")
        } else {
            home().join(".local/share/freergb")
        }
    }
}

#[cfg(not(windows))]
fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

#[cfg(not(windows))]
pub fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|o| o.stdout.starts_with(b"0"))
        .unwrap_or(false)
}

/// Windows: true when we may write below Program Files. Asks for the integrity
/// level of this process: `net session` needs the Server service, which does
/// not run in safe mode.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    hidden(Command::new(system_tool("whoami.exe")).args(["/groups", "/fo", "csv", "/nh"]))
        .output()
        .is_ok_and(|o| policy::is_elevated_token(&String::from_utf8_lossy(&o.stdout)))
}

/// Restarts this executable elevated (UAC) with the same arguments.
#[cfg(windows)]
pub fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args: Vec<String> = std::env::args()
        .skip(1)
        .chain([policy::ELEVATED_FLAG.to_string()])
        .map(|a| format!("'\"{}\"'", a.replace('"', "").replace('\'', "''")))
        .collect();
    let script = format!(
        "$ErrorActionPreference='Stop'; Start-Process -FilePath '{}' -Verb RunAs -ArgumentList {}",
        exe.display().to_string().replace('\'', "''"),
        args.join(",")
    );
    quiet(Command::new(powershell()).args(["-NoProfile", "-Command", &script])) == Some(0)
}

/// Windows started in safe mode (the key exists only then).
pub fn safe_mode() -> bool {
    #[cfg(windows)]
    {
        reg_exists(
            "HKLM\\SYSTEM\\CurrentControlSet\\Control\\SafeBoot\\Option",
            Some("OptionValue"),
        )
    }
    #[cfg(not(windows))]
    false
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn quiet(cmd: &mut Command) -> Option<i32> {
    hidden(cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code())
}

#[cfg(windows)]
fn powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")
}

#[cfg(windows)]
fn system_tool(name: &str) -> PathBuf {
    PathBuf::from(system_dir()).join(name)
}

#[cfg(windows)]
fn system_dir() -> String {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    format!("{}\\System32", PathBuf::from(root).display())
}

/// Runs a bundled PowerShell script hidden; returns its exit code.
#[cfg(windows)]
fn run_script(script: &Path, args: &[&std::ffi::OsStr]) -> Option<i32> {
    let mut cmd = Command::new(powershell());
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(args);
    quiet(&mut cmd)
}

#[cfg(windows)]
fn reg_exists(key: &str, value: Option<&str>) -> bool {
    let mut cmd = Command::new(system_tool("reg.exe"));
    cmd.args(["query", key]);
    if let Some(v) = value {
        cmd.args(["/v", v]);
    }
    quiet(&mut cmd) == Some(0)
}

/// Text of one registry value.
#[cfg(windows)]
fn reg_read(key: &str, value: &str) -> Option<String> {
    let out = hidden(Command::new(system_tool("reg.exe")).args(["query", key, "/v", value]))
        .output()
        .ok()?;
    let text = policy::reg_value(&String::from_utf8_lossy(&out.stdout), value)?;
    // reg.exe writes in the console code page: "Müller" is not readable as UTF-8.
    if text.contains(char::REPLACEMENT_CHARACTER) {
        reg_read_unicode(key, value)
    } else {
        Some(text)
    }
}

#[cfg(windows)]
fn reg_read_unicode(key: &str, value: &str) -> Option<String> {
    let (hive, path) = key.split_once('\\')?;
    let hive = match hive {
        "HKLM" => "HKEY_LOCAL_MACHINE",
        "HKCU" => "HKEY_CURRENT_USER",
        other => other,
    };
    let quoted = |s: &str| s.replace('\'', "''");
    let script = format!(
        "[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false;\
         [Console]::Out.Write([Microsoft.Win32.Registry]::GetValue('{hive}\\{}','{}',''))",
        quoted(path),
        quoted(value)
    );
    let out = hidden(Command::new(powershell()).args(["-NoProfile", "-Command", &script]))
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(windows)]
fn start_menu_group() -> Option<PathBuf> {
    std::env::var_os("ProgramData")
        .map(|p| PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs\\freeRGB"))
}

#[cfg(windows)]
fn desktop_link() -> Option<PathBuf> {
    std::env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Desktop\\freeRGB.lnk"))
}

/// The installation this setup would update, repair or remove.
#[cfg(windows)]
pub fn existing() -> Option<Existing> {
    let location = reg_read(UNINSTALL_KEY, "InstallLocation")
        .or_else(|| reg_read(UNINSTALL_KEY, "Inno Setup: App Path"))?;
    let dir = PathBuf::from(location.trim_end_matches('\\'));
    if !dir.is_absolute() || !dir.is_dir() {
        return None;
    }
    Some(Existing {
        version: reg_read(UNINSTALL_KEY, "DisplayVersion").unwrap_or_default(),
        start_menu: start_menu_group().is_some_and(|g| g.join("freeRGB.lnk").exists()),
        desktop: desktop_link().is_some_and(|d| d.exists()),
        mainboard: mainboard_service_installed(),
        dir,
    })
}

#[cfg(not(windows))]
pub fn existing() -> Option<Existing> {
    let dir = installed_dir().unwrap_or_else(default_dir);
    let manifest = fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let entry = |end: &str| {
        manifest
            .lines()
            .any(|l| l.starts_with('@') && l.ends_with(end))
    };
    Some(Existing {
        version: manifest
            .lines()
            .find_map(|l| l.strip_prefix("#version "))
            .unwrap_or_default()
            .to_string(),
        start_menu: entry("/applications/freergb.desktop"),
        desktop: desktop_dir().is_some_and(|d| d.join("freergb.desktop").exists()),
        mainboard: false,
        dir,
    })
}

/// PawnIO is installed; `Some(true)` when freeRGB brought it along.
pub fn driver(dir: &Path) -> Option<bool> {
    #[cfg(windows)]
    {
        reg_exists(DRIVER_KEY, None).then(|| dir.join(DRIVER_MARKER).exists())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// The protected motherboard service of an earlier installation exists.
pub fn mainboard_service_installed() -> bool {
    #[cfg(windows)]
    return reg_exists(SERVICE_KEY, None);
    #[cfg(not(windows))]
    false
}

/// Laptop, tablet or unknown type: looking for fan chips there can freeze
/// Windows. Same rule as `Test-PortableChassis` in `mainboard-prerequisites.psm1`,
/// which is not on disk yet; a failed check counts as portable.
#[cfg(windows)]
pub fn is_portable() -> bool {
    const SCRIPT: &str = "$c=@();$r=0;\
        try{$c=@(Get-CimInstance Win32_SystemEnclosure|ForEach-Object{$_.ChassisTypes})}catch{};\
        try{$r=[int](Get-CimInstance Win32_ComputerSystem).PCSystemTypeEx}catch{};\
        if($r -in 2,8){exit 1};\
        foreach($t in $c){if($t -in 8,9,10,11,14,30,31,32){exit 1}};\
        if($r -eq 0 -and @($c|Where-Object{$_ -gt 2}).Count -eq 0){exit 1};exit 0";
    static PORTABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PORTABLE.get_or_init(|| {
        quiet(Command::new(powershell()).args(["-NoProfile", "-Command", SCRIPT])) != Some(0)
    })
}
#[cfg(not(windows))]
pub fn is_portable() -> bool {
    false
}

/// Removes the motherboard service: on laptops always, elsewhere when the user
/// switched it off. If that fails it is at least kept from starting.
#[cfg(windows)]
fn retire_mainboard(opts: &Options) -> Notices {
    let _ = fs::remove_file(opts.dir.join("mainboard-provider.json"));
    let disabled =
        quiet(Command::new(system_tool("sc.exe")).args(["config", SERVICE, "start=", "disabled"]))
            == Some(0);
    match (remove_service(&opts.dir, opts.silent), disabled) {
        (Ok(()), _) if is_portable() => vec![t("notice.service_removed_laptop")],
        (Ok(()), _) => Vec::new(),
        (Err(_), true) => vec![t("notice.service_disabled")],
        (Err(_), false) => vec![t("notice.service_stuck")],
    }
}
#[cfg(not(windows))]
fn retire_mainboard(_opts: &Options) -> Notices {
    Vec::new()
}

fn temp_dir() -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("freergb-setup-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Extracts one payload file (by payload path) into `dir`.
#[cfg_attr(not(windows), allow(dead_code))]
fn extract_named(
    exe: &Path,
    entries: &[payload::Entry],
    name: &str,
    dir: &Path,
) -> io::Result<PathBuf> {
    let entry = entries.iter().find(|e| e.path == name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{name}: {}", t("error.damaged")),
        )
    })?;
    let dest = dir.join(name.rsplit('/').next().unwrap_or(name));
    payload::extract(exe, entry, &dest)?;
    Ok(dest)
}

pub fn install(opts: &Options, report: &dyn Fn(f32, String)) -> io::Result<Notices> {
    let exe = std::env::current_exe()?;
    let entries = payload::read_index(&exe)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, t("error.no_payload")))?;
    let tmp = temp_dir()?;
    let result = install_inner(opts, report, &exe, &entries, &tmp);
    let _ = fs::remove_dir_all(&tmp);
    result
}

fn install_inner(
    opts: &Options,
    report: &dyn Fn(f32, String),
    exe: &Path,
    entries: &[payload::Entry],
    tmp: &Path,
) -> io::Result<Notices> {
    // Everything is unpacked next to its target first. A full disk or a damaged
    // download is noticed while the installed version is still untouched.
    fs::create_dir_all(&opts.dir)?;
    let mut swap = payload::Swap::default();
    let total: u64 = entries.iter().map(|e| e.len).sum::<u64>().max(1);
    let mut done = 0u64;
    let mut manifest = format!("#version {VERSION}\n");
    for entry in entries {
        report(
            0.02 + 0.55 * done as f32 / total as f32,
            tf("step.unpack", &entry.path),
        );
        let relative = entry.path.replace('/', std::path::MAIN_SEPARATOR_STR);
        if entry.path.starts_with(PREREQ_DIR) {
            payload::extract(exe, entry, &tmp.join(relative))?;
        } else {
            swap.stage(exe, entry, &opts.dir.join(relative))?;
            manifest.push_str(&entry.path);
            manifest.push('\n');
        }
        done += entry.len;
    }

    report(0.6, t("step.stop"));
    prepare(opts, exe, entries, tmp)?;

    report(0.66, t("step.replace"));
    swap.commit()?;
    let uninstaller = opts.dir.join(UNINSTALLER);
    if exe != uninstaller {
        write_stub(exe, &uninstaller)?;
    }
    // Leftover of an Inno Setup installation replaced by this uninstaller.
    let _ = fs::remove_file(opts.dir.join("unins000.dat"));
    manifest.push_str(UNINSTALLER);
    manifest.push('\n');
    manifest.push_str(SETUP_RESULT);
    manifest.push('\n');
    let _ = fs::write(
        opts.dir.join(SETUP_RESULT),
        format!(
            "setup {VERSION}\nmotherboard selected: {}\n",
            opts.mainboard
        ),
    );

    // Written before the integration too: if that fails, removal still works.
    fs::write(opts.dir.join(MANIFEST), &manifest)?;

    report(0.72, t("step.integrate"));
    for path in integrate(opts)? {
        manifest.push('@');
        manifest.push_str(&path.to_string_lossy());
        manifest.push('\n');
    }
    fs::write(opts.dir.join(MANIFEST), manifest)?;

    // An installed service is always brought up to date, so that no version
    // without the start guard stays behind, unless the user switched it off.
    let installed = mainboard_service_installed();
    let mut notices = if installed && (is_portable() || (!opts.mainboard && !opts.silent)) {
        retire_mainboard(opts)
    } else if (opts.mainboard || installed) && !is_portable() {
        mainboard(opts, tmp, report)
    } else {
        Vec::new()
    };
    if needs_udev_hint(opts) {
        notices.push(t("notice.udev"));
    }
    for notice in &notices {
        record(&opts.dir, &format!("notice: {notice}"));
    }
    record(&opts.dir, "finished");
    report(1.0, t("step.done"));
    Ok(notices)
}

fn record(dir: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut file) = fs::OpenOptions::new()
        .append(true)
        .open(dir.join(SETUP_RESULT))
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Copies only the executable part (without payload) of `exe` to `dest`.
fn write_stub(exe: &Path, dest: &Path) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(exe)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(16)))?;
    let mut trailer = [0u8; 16];
    file.read_exact(&mut trailer)?;
    let stub_len = u64::from_le_bytes(trailer[..8].try_into().unwrap_or([0; 8]));
    file.seek(SeekFrom::Start(0))?;
    let tmp = dest.with_extension("frgb-new");
    let mut out = fs::File::create(&tmp)?;
    io::copy(&mut file.take(stub_len), &mut out)?;
    drop(out);
    if dest.exists() {
        // A running uninstaller cannot be deleted, but it can be renamed.
        let old = dest.with_extension("frgb-old");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(dest, &old);
    }
    fs::rename(&tmp, dest)?;
    let _ = fs::remove_file(dest.with_extension("frgb-old"));
    payload::set_executable(dest)
}

/// Checks and stops before any program file is replaced (Inno `PrepareToInstall`).
#[cfg(windows)]
fn prepare(opts: &Options, exe: &Path, entries: &[payload::Entry], tmp: &Path) -> io::Result<()> {
    use std::ffi::OsStr;
    let fail = |key: &str| Err(io::Error::other(t(key)));
    // HKCU uninstall commands are user-controlled: never run them elevated.
    if reg_exists(LEGACY_USER_KEY, Some("UninstallString")) {
        return fail("error.legacy");
    }
    let service = extract_named(exe, entries, "freergb-mainboard-service.exe", tmp)?;
    let script = extract_named(exe, entries, "prepare-mainboard.ps1", tmp)?;
    let mut args: Vec<&OsStr> = vec![OsStr::new("-MaintenanceBinary"), service.as_os_str()];
    if opts.silent {
        args.push(OsStr::new("-Silent"));
    }
    if run_script(&script, &args) != Some(0) {
        return fail("error.maintenance");
    }
    let stop = extract_named(exe, entries, "stop-installed-tray.ps1", tmp)?;
    if run_script(&stop, &[OsStr::new("-InstallRoot"), opts.dir.as_os_str()]) != Some(0) {
        return fail("error.tray");
    }
    if opts.dir.join("freergbd.exe").exists() {
        let cli = extract_named(exe, entries, "freergb.exe", tmp)?;
        let stopped = quiet(
            Command::new(cli)
                .arg("stop-installed-daemon")
                .arg("--directory")
                .arg(&opts.dir),
        );
        if stopped != Some(0) {
            return fail("error.daemon");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn stop_programs(dir: &Path) {
    for name in ["freergb-gui", "freergb-tray", "freergbd"] {
        quiet(Command::new("pkill").args(["-x", name]));
    }
    // Linux keeps only 15 characters of a process name, so `-x` cannot match.
    let legacy = dir.join("bin/freergb-gui-legacy");
    quiet(
        Command::new("pkill")
            .args(["-f", "--"])
            .arg(format!("^{}", legacy.display())),
    );
}

#[cfg(not(windows))]
fn prepare(
    opts: &Options,
    _exe: &Path,
    _entries: &[payload::Entry],
    _tmp: &Path,
) -> io::Result<()> {
    quiet(Command::new("systemctl").args(["--user", "stop", "freergbd.service"]));
    stop_programs(&opts.dir);
    Ok(())
}

/// Motherboard fan/sensor prerequisites (.NET 4.8, PawnIO, LHM runtime,
/// protected service) via the existing `install-mainboard.ps1`. Failures do
/// not fail the install: lighting works without them.
#[cfg(windows)]
fn mainboard(opts: &Options, tmp: &Path, report: &dyn Fn(f32, String)) -> Notices {
    use std::io::BufRead;
    report(0.78, t("step.mainboard"));
    let Some(owner) = original_user_sid(tmp) else {
        return vec![t("notice.mainboard_failed")];
    };
    let had_driver = reg_exists(DRIVER_KEY, None);
    let mut cmd = Command::new(powershell());
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(opts.dir.join("install-mainboard.ps1"))
        .arg("-InstallRoot")
        .arg(&opts.dir)
        .arg("-ConsentToInstall")
        .arg("-CacheDirectory")
        .arg(tmp.join("prerequisites"))
        .arg("-OwnerSid")
        .arg(&owner)
        .current_dir(&opts.dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = hidden(&mut cmd).spawn() else {
        return vec![t("notice.mainboard_failed")];
    };
    let mut last_step = String::new();
    if let Some(out) = child.stdout.take() {
        // Lines "PROGRESS:<percent>:<text>" drive the progress bar.
        for line in io::BufReader::new(out).split(b'\n').map_while(Result::ok) {
            if let Some((percent, text)) = policy::progress(&line) {
                last_step.clone_from(&text);
                report(0.78 + 0.2 * percent / 100.0, text);
            }
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    record(
        &opts.dir,
        &format!("motherboard script exit: {code:?}, last step: {last_step}"),
    );
    record(
        &opts.dir,
        &format!("PawnIO installed: {}", reg_exists(DRIVER_KEY, None)),
    );
    if !had_driver && reg_exists(DRIVER_KEY, None) {
        let _ = fs::write(opts.dir.join(DRIVER_MARKER), VERSION);
    }
    match code {
        Some(0) => Vec::new(),
        Some(3010) | Some(1641) => vec![t("notice.restart")],
        _ => vec![t("notice.mainboard_failed")],
    }
}

#[cfg(not(windows))]
fn mainboard(_opts: &Options, _tmp: &Path, _report: &dyn Fn(f32, String)) -> Notices {
    Vec::new()
}

/// SID of the signed-in user of this session (owner of its explorer.exe).
#[cfg(windows)]
fn original_user_sid(tmp: &Path) -> Option<String> {
    let target = tmp.join("original-user-sid.txt");
    let script = format!(
        "$s=(Get-Process -Id $PID).SessionId; \
         $o=@(Get-CimInstance Win32_Process -Filter (\"Name='explorer.exe' AND SessionId=\"+$s) | \
         ForEach-Object {{ (Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid).Sid }} | Sort-Object -Unique); \
         if ($o.Count -ne 1) {{ exit 1 }}; [IO.File]::WriteAllText('{}',$o[0])",
        target.display().to_string().replace('\'', "''")
    );
    if quiet(Command::new(powershell()).args(["-NoProfile", "-Command", &script])) != Some(0) {
        return None;
    }
    let sid = fs::read_to_string(target).ok()?.trim().to_string();
    (!sid.is_empty()).then_some(sid)
}

/// Shortcuts, registry, desktop files … Returns extra paths for the manifest.
#[cfg(windows)]
fn integrate(opts: &Options) -> io::Result<Vec<PathBuf>> {
    let dir = &opts.dir;
    let launcher = dir.join("freergb-launcher.exe");
    let mut extra = Vec::new();
    // Deselected options must disappear on upgrade (Inno [InstallDelete]).
    let group = start_menu_group();
    let desktop = desktop_link();
    if let Some(group) = &group {
        for name in [
            "freeRGB.lnk",
            "freeRGB Demo.lnk",
            "freeRGB Classic.lnk",
            "Uninstall freeRGB.lnk",
        ] {
            let _ = fs::remove_file(group.join(name));
        }
        let _ = fs::remove_dir(group);
    }
    if let Some(desktop) = &desktop {
        let _ = fs::remove_file(desktop);
    }
    // The Tauri GUI was replaced by the native freergb-gui.exe.
    let _ = fs::remove_file(dir.join("freergb-desktop.exe"));
    if let (true, Some(group)) = (opts.start_menu, group) {
        fs::create_dir_all(&group)?;
        shortcut(&group.join("freeRGB.lnk"), &launcher, "", dir);
        shortcut(&group.join("freeRGB Demo.lnk"), &launcher, "--demo", dir);
        shortcut(
            &group.join("Uninstall freeRGB.lnk"),
            &dir.join(UNINSTALLER),
            "",
            dir,
        );
        extra.push(group);
    }
    if let (true, Some(desktop)) = (opts.desktop, desktop) {
        shortcut(&desktop, &launcher, "", dir);
        extra.push(desktop);
    }
    let uninstall = format!("\"{}\"", dir.join(UNINSTALLER).display());
    let quiet_uninstall = format!("\"{}\" /VERYSILENT", dir.join(UNINSTALLER).display());
    let icon = launcher.display().to_string();
    let location = format!("{}\\", dir.display());
    for (name, value) in [
        ("DisplayName", APP_NAME),
        ("DisplayVersion", VERSION),
        ("Publisher", "freeRGB Team"),
        ("DisplayIcon", icon.as_str()),
        ("InstallLocation", location.as_str()),
        ("Inno Setup: App Path", location.trim_end_matches('\\')),
        ("UninstallString", uninstall.as_str()),
        ("QuietUninstallString", quiet_uninstall.as_str()),
    ] {
        quiet(Command::new(system_tool("reg.exe")).args([
            "add",
            UNINSTALL_KEY,
            "/v",
            name,
            "/t",
            "REG_SZ",
            "/d",
            value,
            "/f",
        ]));
    }
    for name in ["NoModify", "NoRepair"] {
        quiet(Command::new(system_tool("reg.exe")).args([
            "add",
            UNINSTALL_KEY,
            "/v",
            name,
            "/t",
            "REG_DWORD",
            "/d",
            "1",
            "/f",
        ]));
    }
    // The daemon autostart always stays registered (lighting after login).
    let run = format!("\"{}\" --daemon-only --autostart", launcher.display());
    if quiet(Command::new(system_tool("reg.exe")).args([
        "add", RUN_KEY, "/v", "freeRGB", "/t", "REG_SZ", "/d", &run, "/f",
    ])) != Some(0)
    {
        return Err(io::Error::other(t("error.autostart")));
    }
    Ok(extra)
}

#[cfg(windows)]
fn shortcut(link: &Path, target: &Path, args: &str, workdir: &Path) {
    let q = |p: &Path| p.display().to_string().replace('\'', "''");
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='{}';$s.WorkingDirectory='{}';$s.Save()",
        q(link),
        q(target),
        args.replace('\'', "''"),
        q(workdir)
    );
    quiet(Command::new(powershell()).args(["-NoProfile", "-Command", &script]));
}

#[cfg(not(windows))]
fn integrate(opts: &Options) -> io::Result<Vec<PathBuf>> {
    let dir = &opts.dir;
    let root = is_root();
    let mut extra = Vec::new();
    let (bin_dir, apps_dir, icon_dir, unit_dir) = if root {
        (
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/share/icons/hicolor/256x256/apps"),
            PathBuf::from("/usr/lib/systemd/user"),
        )
    } else {
        let h = home();
        (
            h.join(".local/bin"),
            h.join(".local/share/applications"),
            h.join(".local/share/icons/hicolor/256x256/apps"),
            h.join(".config/systemd/user"),
        )
    };
    fs::create_dir_all(&bin_dir)?;
    for item in fs::read_dir(dir.join("bin"))? {
        let path = item?.path();
        if let Some(name) = path.file_name() {
            let link = bin_dir.join(name);
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(&path, &link)?;
            extra.push(link);
        }
    }
    let share = dir.join("share");
    let icon_src = share.join("freergb.png");
    if icon_src.exists() {
        fs::create_dir_all(&icon_dir)?;
        let icon = icon_dir.join("freergb.png");
        fs::copy(&icon_src, &icon)?;
        extra.push(icon);
    }
    let desktop_dir = desktop_dir();
    let _ = fs::remove_file(apps_dir.join("freergb.desktop"));
    if let Some(d) = &desktop_dir {
        let _ = fs::remove_file(d.join("freergb.desktop"));
    }
    if let Ok(text) = fs::read_to_string(share.join("freergb.desktop")) {
        let gui = dir.join("bin/freergb-gui");
        let text: String = text
            .lines()
            .map(|l| {
                if l.starts_with("Exec=") {
                    format!("Exec={}", gui.display())
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if opts.start_menu {
            fs::create_dir_all(&apps_dir)?;
            let desktop = apps_dir.join("freergb.desktop");
            fs::write(&desktop, &text)?;
            extra.push(desktop);
        }
        if let (true, Some(desk)) = (opts.desktop, desktop_dir) {
            let file = desk.join("freergb.desktop");
            if fs::write(&file, &text).is_ok() {
                let _ = payload::set_executable(&file);
                extra.push(file);
            }
        }
    }
    if let Ok(unit) = fs::read_to_string(share.join("freergbd.service")) {
        fs::create_dir_all(&unit_dir)?;
        let daemon = dir.join("bin/freergbd");
        let unit: String = unit
            .lines()
            .map(|l| {
                if l.starts_with("ExecStart=") {
                    format!("ExecStart={}", daemon.display())
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let path = unit_dir.join("freergbd.service");
        fs::write(&path, unit)?;
        extra.push(path);
        if !root {
            quiet(Command::new("systemctl").args(["--user", "daemon-reload"]));
            let verb = if opts.autostart { "enable" } else { "disable" };
            quiet(Command::new("systemctl").args(["--user", verb, "--now", "freergbd.service"]));
        }
    }
    let rules = share.join("60-freergb.rules");
    if root && rules.exists() {
        fs::create_dir_all("/etc/udev/rules.d")?;
        let dest = PathBuf::from("/etc/udev/rules.d/60-freergb.rules");
        fs::copy(&rules, &dest)?;
        extra.push(dest);
        quiet(Command::new("udevadm").args(["control", "--reload-rules"]));
        quiet(Command::new("udevadm").arg("trigger"));
    }
    Ok(extra)
}

#[cfg(not(windows))]
fn desktop_dir() -> Option<PathBuf> {
    let out = Command::new("xdg-user-dir").arg("DESKTOP").output().ok()?;
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
    path.is_dir().then_some(path)
}

/// Linux: true when udev rules could not be installed (non-root install).
fn needs_udev_hint(opts: &Options) -> bool {
    #[cfg(windows)]
    {
        let _ = opts;
        false
    }
    #[cfg(not(windows))]
    {
        !is_root() && opts.dir.join("share/60-freergb.rules").exists()
    }
}

/// True when this executable is an installed uninstaller (by file name).
pub fn is_uninstaller_exe() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .is_some_and(|n| n == UNINSTALLER)
}

/// Directory of an installed copy when running as its uninstaller.
pub fn installed_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    dir.join(MANIFEST).exists().then_some(dir)
}

pub fn uninstall(
    dir: &Path,
    removal: Removal,
    report: &dyn Fn(f32, String),
) -> io::Result<Notices> {
    let manifest = fs::read_to_string(dir.join(MANIFEST))
        .map_err(|_| io::Error::other(t("error.not_installed")))?;
    let mut notices = Vec::new();
    stop_for_uninstall(dir, removal, report)?;
    #[cfg(windows)]
    if removal.driver {
        report(0.3, t("step.driver"));
        if !remove_driver() {
            notices.push(t("notice.driver_kept"));
        }
    }
    let lines: Vec<&str> = manifest
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let count = lines.len().max(1) as f32;
    let mut left = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        report(0.4 + 0.45 * i as f32 / count, tf("step.remove", line));
        let path = match line.strip_prefix('@') {
            Some(absolute) => PathBuf::from(absolute),
            None if *line == UNINSTALLER => continue,
            None => dir.join(line.replace('/', std::path::MAIN_SEPARATOR_STR)),
        };
        if path.is_dir() && !path.is_symlink() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
        if !line.starts_with('@') {
            let _ = fs::remove_file(format!("{}.frgb-old", path.display()));
        }
        if path.symlink_metadata().is_ok() {
            left.push(line.trim_start_matches('@').to_string());
        }
    }
    if removal.data {
        report(0.88, t("step.data"));
        for folder in data_dirs() {
            remove_tree(&folder);
        }
    }
    if !left.is_empty() {
        notices.push(tf("notice.leftover", &left.join(", ")));
    }
    let _ = fs::remove_file(dir.join(MANIFEST));
    let _ = fs::remove_file(dir.join(UNINSTALLER).with_extension("frgb-old"));
    remove_empty_dirs(dir, &lines);
    #[cfg(windows)]
    {
        // Files written later by the service, its installer and this setup.
        for name in [
            "mainboard-provider.json",
            "mainboard-install-result.json",
            "mainboard-maintenance-result.json",
            "mainboard-maintenance.lock",
            "mainboard-start-pending.json",
            "mainboard-start-blocked.json",
            DRIVER_MARKER,
            PENDING_REMOVAL,
        ] {
            let _ = fs::remove_file(dir.join(name));
        }
        quiet(Command::new(system_tool("reg.exe")).args(["delete", UNINSTALL_KEY, "/f"]));
        // A running exe cannot delete itself: let cmd remove it after we exit.
        // Only our own default folder is removed with everything in it; a
        // folder the user picked may hold other files.
        let whole = if dir == default_dir() { "/s /q " } else { "" };
        let script = format!(
            "ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir {whole}\"{}\"",
            dir.join(UNINSTALLER).display(),
            dir.display()
        );
        use std::os::windows::process::CommandExt;
        let _ = hidden(
            Command::new(system_tool("cmd.exe"))
                .raw_arg(format!("/D /S /C \"{script}\""))
                .current_dir(system_dir()),
        )
        .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = fs::remove_file(dir.join(UNINSTALLER));
        let _ = fs::remove_dir(dir);
    }
    report(1.0, t("step.done"));
    Ok(notices)
}

/// Deletes a folder without following links that lead out of it.
fn remove_tree(path: &Path) {
    if path.is_symlink() {
        let _ = fs::remove_file(path).or_else(|_| fs::remove_dir(path));
    } else {
        let _ = fs::remove_dir_all(path);
    }
}

/// Profiles, settings and logs of the signed-in user.
#[cfg(windows)]
fn data_dirs() -> Vec<PathBuf> {
    // Setup may run under another administrator account than the desktop user.
    let profile = temp_dir()
        .ok()
        .and_then(|tmp| {
            let sid = original_user_sid(&tmp);
            let _ = fs::remove_dir_all(&tmp);
            sid
        })
        .and_then(|sid| {
            reg_read(
                &format!(
                    "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList\\{sid}"
                ),
                "ProfileImagePath",
            )
        })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir());
    match profile {
        Some(p) => vec![
            p.join("AppData\\Roaming\\freeRGB"),
            p.join("AppData\\Local\\freeRGB"),
        ],
        None => ["APPDATA", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| PathBuf::from(p).join("freeRGB"))
            .collect(),
    }
}

#[cfg(not(windows))]
fn data_dirs() -> Vec<PathBuf> {
    [
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_STATE_HOME", ".local/state"),
        ("XDG_CACHE_HOME", ".cache"),
    ]
    .iter()
    .map(|(var, fallback)| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(fallback))
            .join("freergb")
    })
    .collect()
}

/// Ends everything that belongs to freeRGB. The autostart goes first: even if
/// a later step fails, the next start of Windows is free of freeRGB.
#[cfg(windows)]
fn stop_for_uninstall(
    dir: &Path,
    removal: Removal,
    report: &dyn Fn(f32, String),
) -> io::Result<()> {
    use std::ffi::OsStr;
    report(0.04, t("step.autostart_off"));
    quiet(Command::new(system_tool("reg.exe")).args(["delete", RUN_KEY, "/v", "freeRGB", "/f"]));
    let broker = broker_dir().is_some_and(|p| p.exists());
    if reg_exists(SERVICE_KEY, None) || broker {
        report(0.1, t("step.service"));
        quiet(Command::new(system_tool("sc.exe")).args(["config", SERVICE, "start=", "disabled"]));
        remove_service(dir, removal.silent)?;
    }
    report(0.25, t("step.stop"));
    let tray = dir.join("stop-installed-tray.ps1");
    if tray.exists() && run_script(&tray, &[OsStr::new("-InstallRoot"), dir.as_os_str()]) != Some(0)
    {
        return Err(io::Error::other(t("error.tray")));
    }
    let cli = dir.join("freergb.exe");
    if cli.exists() {
        quiet(
            Command::new(&cli)
                .arg("stop-installed-daemon")
                .arg("--directory")
                .arg(dir),
        );
    }
    Ok(())
}

#[cfg(windows)]
fn broker_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("freeRGB\\MainboardBroker"))
}

/// The service's own maintenance tool hands the fans back to the firmware and
/// then removes the service. It refuses when its records are damaged or belong
/// to another account, which must not lock the user in. After a restart with
/// the service disabled (or in safe mode) the firmware already controls the
/// fans, so the registration and files can be deleted directly.
#[cfg(windows)]
fn remove_service(dir: &Path, silent: bool) -> io::Result<()> {
    use std::ffi::OsStr;
    let mut args: Vec<&OsStr> = vec![
        OsStr::new("-InstallRoot"),
        dir.as_os_str(),
        OsStr::new("-ConsentToRemove"),
    ];
    if silent {
        args.push(OsStr::new("-Silent"));
    }
    if run_script(&dir.join("remove-mainboard.ps1"), &args) == Some(0) {
        return Ok(());
    }
    let marker = dir.join(PENDING_REMOVAL);
    let boot = boot_time();
    let earlier = fs::read_to_string(&marker).ok();
    if !policy::may_force_removal(safe_mode(), earlier.as_deref(), boot.as_deref()) {
        if let (None, Some(boot)) = (&earlier, &boot) {
            let _ = fs::write(&marker, boot);
        }
        return Err(io::Error::other(t("error.service_restart")));
    }
    quiet(Command::new(system_tool("sc.exe")).args(["delete", SERVICE]));
    if let Some(broker) = broker_dir() {
        remove_tree(&broker);
    }
    if reg_exists(SERVICE_KEY, None) {
        return Err(io::Error::other(t("error.service_restart")));
    }
    Ok(())
}

/// Identifies the current start of Windows.
#[cfg(windows)]
fn boot_time() -> Option<String> {
    let script = "(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToUniversalTime().ToString('yyyyMMddHHmm')";
    let out = hidden(Command::new(powershell()).args(["-NoProfile", "-Command", script]))
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Runs PawnIO's own registered uninstaller; true when the driver is gone.
#[cfg(windows)]
fn remove_driver() -> bool {
    use std::os::windows::process::CommandExt;
    let command = reg_read(DRIVER_UNINSTALL_KEY, "UninstallString");
    if let Some((file, params)) = command.and_then(|c| policy::split_uninstaller(&c, &system_dir()))
    {
        let _ = Command::new(file).raw_arg(&params).status();
    }
    !reg_exists(DRIVER_KEY, None)
}

#[cfg(not(windows))]
fn stop_for_uninstall(
    dir: &Path,
    _removal: Removal,
    report: &dyn Fn(f32, String),
) -> io::Result<()> {
    report(0.1, t("step.stop"));
    quiet(Command::new("systemctl").args(["--user", "disable", "--now", "freergbd.service"]));
    stop_programs(dir);
    Ok(())
}

/// Removes the subfolders setup created, deepest first. A folder that still
/// holds anything stays, and so does every folder setup did not create.
fn remove_empty_dirs(dir: &Path, installed: &[&str]) {
    let mut folders: Vec<&Path> = installed
        .iter()
        .filter(|line| !line.starts_with('@'))
        .flat_map(|line| Path::new(line).ancestors().skip(1))
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    folders.sort_by_key(|folder| (std::cmp::Reverse(folder.components().count()), *folder));
    folders.dedup();
    for folder in folders {
        let _ = fs::remove_dir(dir.join(folder));
    }
}

/// Opens the app as the signed-in user. Setup runs as administrator, and a
/// child process would inherit that; Explorer starts it with normal rights.
/// Returns whether the app is on its way.
pub fn launch_app(dir: &Path) -> bool {
    // On Linux there is no way back from root to the signed-in user.
    #[cfg(not(windows))]
    if is_root() {
        return false;
    }
    #[cfg(windows)]
    let mut command = {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut explorer = Command::new(PathBuf::from(root).join("explorer.exe"));
        explorer.arg(dir.join("freergb-launcher.exe"));
        explorer
    };
    #[cfg(not(windows))]
    let mut command = Command::new(dir.join("bin/freergb-gui"));
    command.current_dir(dir).spawn().is_ok()
}

/// Another RGB product found in Windows' app list.
#[derive(Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Competitor {
    pub hive: String,
    pub key: String,
    pub name: String,
    pub publisher: String,
    pub command: String,
    pub selected: bool,
    /// Result of the vendor's uninstaller, shown below the name.
    pub note: String,
}

/// Scans the uninstall entries of HKLM/HKCU (64 and 32 bit) for known products.
#[cfg(windows)]
pub fn scan_competitors() -> Vec<Competitor> {
    let script = "[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false;\
        foreach($h in 'HKLM','HKCU'){foreach($p in 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall',\
        'Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall'){\
        Get-ChildItem -LiteralPath \"${h}:\\$p\" -ErrorAction SilentlyContinue | ForEach-Object {\
        $v=Get-ItemProperty -LiteralPath $_.PSPath -ErrorAction SilentlyContinue;\
        if($v.DisplayName -and $v.UninstallString){\
        [Console]::Out.WriteLine(($h,(\"$p\\\"+$_.PSChildName),$v.DisplayName,$v.Publisher,$v.UninstallString) -join \"`t\")}}}}";
    let Ok(out) =
        hidden(Command::new(powershell()).args(["-NoProfile", "-Command", script])).output()
    else {
        return Vec::new();
    };
    let mut found: Vec<Competitor> = Vec::new();
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.trim_start_matches('\u{feff}').lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        let [hive, key, name, publisher, command] = parts[..] else {
            continue;
        };
        if crate::policy::product_family(name, publisher).is_none() {
            continue;
        }
        if found
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(name) && c.command.eq_ignore_ascii_case(command))
        {
            continue;
        }
        found.push(Competitor {
            hive: hive.into(),
            key: key.into(),
            name: name.into(),
            publisher: publisher.into(),
            command: command.into(),
            selected: false,
            note: String::new(),
        });
        if found.len() >= 64 {
            break;
        }
    }
    found
}

#[cfg(not(windows))]
pub fn scan_competitors() -> Vec<Competitor> {
    Vec::new()
}

/// Starts one vendor uninstaller (re-validated) and waits; returns a message.
#[cfg(windows)]
pub fn uninstall_competitor(c: &Competitor) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    if !crate::policy::machine_uninstaller(&c.hive) {
        // Entries of this user could be changed by any program: never run them
        // with administrator rights.
        return Err(t("others.user_entry"));
    }
    // Re-read the exact registered entry; never execute a stale changed command.
    let full = format!("{}\\{}", c.hive, c.key);
    if reg_read(&full, "DisplayName").as_deref() != Some(c.name.as_str())
        || reg_read(&full, "UninstallString").as_deref() != Some(c.command.as_str())
    {
        return Err(t("others.user_entry"));
    }
    let Some((file, params)) = policy::split_uninstaller(&c.command, &system_dir()) else {
        return Err(t("others.user_entry"));
    };
    if !Path::new(&file).exists() {
        return Err(t("others.user_entry"));
    }
    let mut cmd = Command::new(&file);
    cmd.raw_arg(&params);
    if let Some(parent) = Path::new(&file).parent() {
        cmd.current_dir(parent);
    }
    match cmd.status().ok().and_then(|s| s.code()) {
        Some(0) => Ok(t("others.finished")),
        Some(3010) | Some(1641) => Ok(t("others.restart")),
        _ => Err(t("others.cancelled")),
    }
}

#[cfg(not(windows))]
pub fn uninstall_competitor(_c: &Competitor) -> Result<String, String> {
    Err(t("others.user_entry"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_empty_folders_from_the_manifest_are_removed() {
        let root = std::env::temp_dir().join(format!("frgb-folders-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["licenses/deep", "kept", "foreign"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("kept/user.txt"), "mine").unwrap();
        remove_empty_dirs(
            &root,
            &["freergb.exe", "licenses/a", "licenses/deep/b", "kept/c"],
        );
        assert!(!root.join("licenses").exists());
        assert!(root.join("kept/user.txt").exists());
        assert!(root.join("foreign").exists());
        assert!(root.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
