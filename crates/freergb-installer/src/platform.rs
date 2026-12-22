//! Install / uninstall steps for Windows and Linux. Everything runs on a
//! worker thread and reports progress through `report`.
//!
//! Windows behaviour matches the former Inno Setup installer (same uninstall
//! registry key, `unins000.exe`, Start-menu group, `--daemon-only` autostart,
//! motherboard prerequisites through the existing PowerShell scripts), so an
//! upgrade over an Inno installation keeps working.

use crate::payload;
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
const SERVICE_KEY: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Services\\freeRGBMainboard";

#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub start_menu: bool,
    pub desktop: bool,
    /// Linux only; Windows always registers the daemon autostart.
    pub autostart: bool,
    pub launch: bool,
    /// Windows: install motherboard fan/sensor prerequisites. Never on laptops;
    /// an already installed service is updated even when this is off.
    pub mainboard: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub silent: bool,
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

/// Windows: true when we may write below Program Files.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    Command::new("net")
        .arg("session")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Restarts this executable elevated (UAC) with the same arguments.
#[cfg(windows)]
pub fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args: Vec<String> = std::env::args()
        .skip(1)
        .map(|a| format!("'{}'", a.replace('\'', "''")))
        .collect();
    let mut script = format!(
        "Start-Process -FilePath '{}' -Verb RunAs",
        exe.display().to_string().replace('\'', "''")
    );
    if !args.is_empty() {
        script.push_str(&format!(" -ArgumentList {}", args.join(",")));
    }
    hidden(Command::new(powershell()).args(["-NoProfile", "-Command", &script]))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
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
    let mut cmd = Command::new("reg");
    cmd.args(["query", key]);
    if let Some(v) = value {
        cmd.args(["/v", v]);
    }
    quiet(&mut cmd) == Some(0)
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

/// Removes the motherboard service that earlier versions installed on laptops.
/// If that fails it is at least kept from starting with Windows.
#[cfg(windows)]
fn retire_mainboard(opts: &Options) -> Notices {
    use std::ffi::OsStr;
    let mut args = vec![
        OsStr::new("-InstallRoot"),
        opts.dir.as_os_str(),
        OsStr::new("-ConsentToRemove"),
    ];
    if opts.silent {
        args.push(OsStr::new("-Silent"));
    }
    let _ = fs::remove_file(opts.dir.join("mainboard-provider.json"));
    if run_script(&opts.dir.join("remove-mainboard.ps1"), &args) == Some(0) {
        return vec!["Der Mainboard-Dienst wurde entfernt, weil er auf Laptops Windows einfrieren kann. \
                     Den Treiber PawnIO kannst du unter Windows-Einstellungen > Apps selbst entfernen, \
                     falls ihn kein anderes Programm braucht."
            .into()];
    }
    let disabled =
        quiet(Command::new("sc").args(["config", "freeRGBMainboard", "start=", "disabled"]))
            == Some(0);
    vec![if disabled {
        "Der Mainboard-Dienst ließ sich nicht entfernen und wurde deshalb abgeschaltet. \
         Er startet nicht mehr mit Windows."
    } else {
        "Der Mainboard-Dienst ließ sich weder entfernen noch abschalten. Bitte freeRGB deinstallieren: \
         Der Dienst kann auf Laptops Windows einfrieren."
    }
    .into()]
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
    let entry = entries
        .iter()
        .find(|e| e.path == name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{name} fehlt im Setup")))?;
    let dest = dir.join(name.rsplit('/').next().unwrap_or(name));
    payload::extract(exe, entry, &dest)?;
    Ok(dest)
}

pub fn install(opts: &Options, report: &dyn Fn(f32, String)) -> io::Result<Notices> {
    let exe = std::env::current_exe()?;
    let entries = payload::read_index(&exe)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Dieses Setup enthält keine Programmdateien (Payload fehlt).",
        )
    })?;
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
    report(
        0.02,
        "Vorbereitung: laufende freeRGB-Komponenten werden beendet …".into(),
    );
    prepare(opts, exe, entries, tmp)?;
    fs::create_dir_all(&opts.dir)?;

    let total: u64 = entries.iter().map(|e| e.len).sum::<u64>().max(1);
    let mut done = 0u64;
    let mut manifest = String::new();
    for entry in entries {
        report(
            0.05 + 0.65 * done as f32 / total as f32,
            format!("Kopiere {}", entry.path),
        );
        let base = if entry.path.starts_with(PREREQ_DIR) {
            tmp
        } else {
            opts.dir.as_path()
        };
        let dest = base.join(entry.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        payload::extract(exe, entry, &dest)?;
        if !entry.path.starts_with(PREREQ_DIR) {
            manifest.push_str(&entry.path);
            manifest.push('\n');
        }
        done += entry.len;
    }

    report(0.72, "Deinstallationsprogramm wird angelegt …".into());
    let uninstaller = opts.dir.join(UNINSTALLER);
    if exe != uninstaller {
        write_stub(exe, &uninstaller)?;
    }
    // Leftover of an Inno Setup installation replaced by this uninstaller.
    let _ = fs::remove_file(opts.dir.join("unins000.dat"));
    manifest.push_str(UNINSTALLER);
    manifest.push('\n');

    report(0.75, "Verknüpfungen und Systemintegration …".into());
    for path in integrate(opts)? {
        manifest.push('@');
        manifest.push_str(&path.to_string_lossy());
        manifest.push('\n');
    }
    fs::write(opts.dir.join(MANIFEST), manifest)?;

    // An installed service is always brought up to date, so that no version
    // without the start guard stays behind.
    let installed = mainboard_service_installed();
    let notices = if installed && is_portable() {
        retire_mainboard(opts)
    } else if (opts.mainboard || installed) && !is_portable() {
        mainboard(opts, tmp, report)
    } else {
        Vec::new()
    };
    report(1.0, "Fertig.".into());
    Ok(notices)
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
    payload::set_executable(dest)
}

/// Checks and stops before any program file is replaced (Inno `PrepareToInstall`).
#[cfg(windows)]
fn prepare(opts: &Options, exe: &Path, entries: &[payload::Entry], tmp: &Path) -> io::Result<()> {
    use std::ffi::OsStr;
    let fail = |m: &str| Err(io::Error::other(m.to_string()));
    // HKCU uninstall commands are user-controlled: never run them elevated.
    if reg_exists(LEGACY_USER_KEY, Some("UninstallString")) {
        return fail(
            "Bitte die frühere Installation für diesen Benutzer zuerst über Windows-Einstellungen > Apps \
             deinstallieren und Setup erneut starten. Benutzerprofile bleiben erhalten.",
        );
    }
    let service = extract_named(exe, entries, "freergb-mainboard-service.exe", tmp)?;
    let script = extract_named(exe, entries, "prepare-mainboard.ps1", tmp)?;
    let mut args: Vec<&OsStr> = vec![OsStr::new("-MaintenanceBinary"), service.as_os_str()];
    if opts.silent {
        args.push(OsStr::new("-Silent"));
    }
    match run_script(&script, &args) {
        None => return fail("Mainboard-Wartung konnte nicht gestartet werden. Programmdateien bleiben erhalten."),
        Some(0) => {}
        Some(_) => return fail("Mainboard-Rückgabe nicht bestätigt oder UAC abgebrochen. Programmdateien bleiben erhalten."),
    }
    let stop = extract_named(exe, entries, "stop-installed-tray.ps1", tmp)?;
    if run_script(&stop, &[OsStr::new("-InstallRoot"), opts.dir.as_os_str()]) != Some(0) {
        return fail(
            "Bitte die installierte freeRGB-Tray-Anwendung schließen und Setup erneut starten.",
        );
    }
    if opts.dir.join("freergbd.exe").exists() {
        let cli = extract_named(exe, entries, "freergb.exe", tmp)?;
        match quiet(
            Command::new(cli)
                .arg("stop-installed-daemon")
                .arg("--directory")
                .arg(&opts.dir),
        ) {
            None => {
                return fail("freeRGB konnte nicht geprüft werden. Bitte GUI und Daemon schließen.")
            }
            Some(0) => {}
            Some(_) => {
                return fail(
                    "Bitte freeRGB schließen und den Daemon beenden, dann erneut versuchen. \
                     Ältere Daemons müssen manuell geschlossen werden.",
                )
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn prepare(
    _opts: &Options,
    _exe: &Path,
    _entries: &[payload::Entry],
    _tmp: &Path,
) -> io::Result<()> {
    quiet(Command::new("systemctl").args(["--user", "stop", "freergbd.service"]));
    for name in ["freergb-gui", "freergb-tray", "freergbd"] {
        quiet(Command::new("pkill").args(["-x", name]));
    }
    Ok(())
}

/// Motherboard fan/sensor prerequisites (.NET 4.8, PawnIO, LHM runtime,
/// protected service) via the existing `install-mainboard.ps1`. Failures do
/// not fail the install: lighting works without them.
#[cfg(windows)]
fn mainboard(opts: &Options, tmp: &Path, report: &dyn Fn(f32, String)) -> Notices {
    use std::io::BufRead;
    report(
        0.78,
        "Mainboard-Lüfter- und Sensorunterstützung wird eingerichtet …".into(),
    );
    let Some(owner) = original_user_sid(tmp) else {
        return vec!["Der angemeldete Benutzer konnte nicht ermittelt werden. Mainboard-Komponenten wurden nicht \
                     installiert. Die Beleuchtung funktioniert trotzdem; Setup bitte vom gewünschten Konto erneut starten."
            .into()];
    };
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
        return vec!["Die Mainboard-Komponenten konnten nicht gestartet werden.".into()];
    };
    if let Some(out) = child.stdout.take() {
        // Lines "PROGRESS:<percent>:<text>" drive the progress bar.
        for line in io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Some((pct, text)) = line
                .strip_prefix("PROGRESS:")
                .and_then(|r| r.split_once(':'))
            {
                let pct: f32 = pct.trim().parse().unwrap_or(0.0);
                report(0.78 + 0.2 * pct.clamp(0.0, 100.0) / 100.0, text.to_string());
            }
        }
    }
    match child.wait().ok().and_then(|s| s.code()) {
        Some(0) => Vec::new(),
        Some(3010) | Some(1641) => vec!["Windows muss neu gestartet werden, um die Treiberinstallation abzuschließen. \
                                         Danach freeRGB Setup erneut ausführen, um den geschützten Lüfterdienst fertig einzurichten."
            .into()],
        _ => vec!["Die Mainboard-Komponenten wurden nicht vollständig eingerichtet (z. B. Treiber-Setup oder \
                   Administratorabfrage abgebrochen, Download fehlgeschlagen). Die Beleuchtung funktioniert trotzdem; \
                   Lüftersteuerung bleibt bis zum erneuten Setup aus. Details: mainboard-install-result.json im Installationsordner."
            .into()],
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
    let common = |var: &str| std::env::var_os(var).map(PathBuf::from);
    // Deselected options must disappear on upgrade (Inno [InstallDelete]).
    let group = common("ProgramData")
        .map(|pd| pd.join("Microsoft\\Windows\\Start Menu\\Programs\\freeRGB"));
    let desktop = common("PUBLIC").map(|p| p.join("Desktop\\freeRGB.lnk"));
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
        quiet(Command::new("reg").args([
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
        quiet(Command::new("reg").args([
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
    if quiet(Command::new("reg").args([
        "add", RUN_KEY, "/v", "freeRGB", "/t", "REG_SZ", "/d", &run, "/f",
    ])) != Some(0)
    {
        return Err(io::Error::other(
            "Autostart-Eintrag konnte nicht angelegt werden.",
        ));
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
pub fn needs_udev_hint(opts: &Options) -> bool {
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

pub fn uninstall(dir: &Path, silent: bool, report: &dyn Fn(f32, String)) -> io::Result<Notices> {
    report(0.05, "Laufende freeRGB-Komponenten werden beendet …".into());
    stop_for_uninstall(dir, silent)?;
    let manifest = fs::read_to_string(dir.join(MANIFEST))?;
    let lines: Vec<&str> = manifest.lines().filter(|l| !l.is_empty()).collect();
    let count = lines.len().max(1) as f32;
    for (i, line) in lines.iter().enumerate() {
        report(0.1 + 0.8 * i as f32 / count, format!("Entferne {line}"));
        if let Some(abs) = line.strip_prefix('@') {
            let p = Path::new(abs);
            let _ = if p.is_dir() {
                fs::remove_dir_all(p)
            } else {
                fs::remove_file(p)
            };
        } else if *line != UNINSTALLER {
            let _ = fs::remove_file(dir.join(line.replace('/', std::path::MAIN_SEPARATOR_STR)));
        }
    }
    let _ = fs::remove_file(dir.join(MANIFEST));
    let _ = fs::remove_file(dir.join("mainboard-provider.json"));
    #[cfg(windows)]
    {
        quiet(Command::new("reg").args(["delete", UNINSTALL_KEY, "/f"]));
        quiet(Command::new("reg").args(["delete", RUN_KEY, "/v", "freeRGB", "/f"]));
        let _ = fs::remove_file(dir.join("unins000.frgb-old"));
        // A running exe cannot delete itself: let cmd remove it after we exit.
        let me = dir.join(UNINSTALLER);
        let script = format!(
            "ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
            me.display(),
            dir.display()
        );
        let _ = hidden(Command::new("cmd").args(["/C", &script])).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = fs::remove_file(dir.join(UNINSTALLER));
        remove_empty_dirs(dir);
    }
    report(1.0, "Fertig.".into());
    Ok(Vec::new())
}

/// Inno `CurUninstallStepChanged`: remove the owned mainboard service and stop
/// the installed tray/daemon before any file is removed; abort otherwise.
#[cfg(windows)]
fn stop_for_uninstall(dir: &Path, silent: bool) -> io::Result<()> {
    use std::ffi::OsStr;
    let broker = std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join("freeRGB\\MainboardBroker"))
        .is_some_and(|p| p.exists());
    if reg_exists(SERVICE_KEY, None) || broker {
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("-InstallRoot"),
            dir.as_os_str(),
            OsStr::new("-ConsentToRemove"),
        ];
        if silent {
            args.push(OsStr::new("-Silent"));
        }
        match run_script(&dir.join("remove-mainboard.ps1"), &args) {
            None => {
                return Err(io::Error::other(
                    "Der Mainboard-Dienst konnte nicht entfernt werden. Die Deinstallation wurde vor dem Entfernen \
                     der Programmdateien angehalten.",
                ))
            }
            Some(0) => {}
            Some(_) => {
                return Err(io::Error::other(
                    "Der Mainboard-Dienst wurde nicht entfernt oder die Administratorabfrage wurde abgebrochen. \
                     freeRGB bleibt für einen erneuten Versuch installiert. Details: Program Files\\freeRGB\\mainboard-maintenance-result.json",
                ))
            }
        }
    }
    if run_script(
        &dir.join("stop-installed-tray.ps1"),
        &[OsStr::new("-InstallRoot"), dir.as_os_str()],
    ) != Some(0)
    {
        return Err(io::Error::other(
            "Die installierte freeRGB-Tray-Anwendung konnte nicht beendet werden. Programmdateien bleiben erhalten.",
        ));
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

#[cfg(not(windows))]
fn stop_for_uninstall(_dir: &Path, _silent: bool) -> io::Result<()> {
    quiet(Command::new("systemctl").args(["--user", "disable", "--now", "freergbd.service"]));
    for name in ["freergb-gui", "freergb-tray", "freergbd"] {
        quiet(Command::new("pkill").args(["-x", name]));
    }
    Ok(())
}

#[cfg(not(windows))]
fn remove_empty_dirs(dir: &Path) {
    if let Ok(items) = fs::read_dir(dir) {
        for item in items.flatten() {
            if item.path().is_dir() {
                remove_empty_dirs(&item.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

pub fn launch_app(dir: &Path) {
    #[cfg(windows)]
    let target = dir.join("freergb-launcher.exe");
    #[cfg(not(windows))]
    let target = dir.join("bin/freergb-gui");
    let _ = Command::new(target).current_dir(dir).spawn();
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
    pub attempted: bool,
}

/// Scans the uninstall entries of HKLM/HKCU (64 and 32 bit) for known products.
#[cfg(windows)]
pub fn scan_competitors() -> Vec<Competitor> {
    let script = "foreach($h in 'HKLM','HKCU'){foreach($p in 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall',\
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
    for line in String::from_utf8_lossy(&out.stdout).lines() {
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
            attempted: false,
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
        return Err(format!(
            "Programmeinträge dieses Benutzers werden aus Sicherheitsgründen nicht erhöht ausgeführt. \
             Bitte {} über Windows-Einstellungen > Apps entfernen.",
            c.name
        ));
    }
    // Re-read the exact registered entry; never execute a stale changed command.
    let full = format!("{}\\{}", c.hive, c.key);
    let read = |value: &str| -> Option<String> {
        let out = Command::new("reg")
            .args(["query", &full, "/v", value])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let line = text.lines().find(|l| l.trim_start().starts_with(value))?;
        let rest = &line[line.find("REG_")?..];
        let data = rest.split_once("    ").map(|(_, d)| d)?;
        Some(data.trim().to_string())
    };
    if read("DisplayName").as_deref() != Some(c.name.as_str())
        || read("UninstallString").as_deref() != Some(c.command.as_str())
    {
        return Err(format!(
            "Der Eintrag wurde geändert oder entfernt: {}. Bitte Windows-Einstellungen > Apps verwenden.",
            c.name
        ));
    }
    let Some((file, params)) = crate::policy::split_uninstaller(&c.command, &system_dir()) else {
        return Err(format!(
            "Dieser Deinstallationsbefehl kann nicht eindeutig gestartet werden: {}. Bitte Windows-Einstellungen > Apps verwenden.",
            c.name
        ));
    };
    if !Path::new(&file).exists() {
        return Err(format!(
            "Deinstaller nicht gefunden: {}. Bitte Windows-Einstellungen > Apps verwenden.",
            c.name
        ));
    }
    let mut cmd = Command::new(&file);
    cmd.raw_arg(&params);
    if let Some(parent) = Path::new(&file).parent() {
        cmd.current_dir(parent);
    }
    match cmd.status() {
        Ok(s) => match s.code() {
            Some(0) => Ok(format!("{}: Deinstaller beendet.", c.name)),
            Some(3010) | Some(1641) => Ok(format!(
                "{}: Der Hersteller meldet einen nötigen Neustart. Bitte vor der Hardware-Nutzung neu starten.",
                c.name
            )),
            code => Ok(format!(
                "{}: Rückgabecode {}. Möglicherweise wurde abgebrochen. Bitte den Herstellerdialog bzw. Windows-Apps prüfen.",
                c.name,
                code.unwrap_or(-1)
            )),
        },
        Err(e) => Err(format!("Deinstaller konnte nicht gestartet werden: {} ({e})", c.name)),
    }
}

#[cfg(not(windows))]
pub fn uninstall_competitor(_c: &Competitor) -> Result<String, String> {
    Err("Nur unter Windows verfügbar.".into())
}
