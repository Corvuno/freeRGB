//! `freeRGB.exe` of the portable folder: installs an update package that lies
//! there, then runs `start.ps1` without a console. A copy of it stands in for
//! `app\freergb-launcher.exe`. `--autostart` (at sign-in) starts the lights
//! without a window.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::VerifyingKey;
use freergb_portable::update::{Folder, Outcome, System};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

/// Packages have to be signed with the other half of this key.
const KEY: &str = include_str!("../../package-key.txt");
/// `start.ps1` ends with this when the service or the window does not come up.
const DID_NOT_START: i32 = 3;
const CHECK_TIME: Duration = Duration::from_secs(30);
/// How long a second start waits for an update that is going on.
const TURN: Duration = Duration::from_secs(180);

struct Pc {
    root: PathBuf,
    work: PathBuf,
    boot: bool,
}

fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn wait(mut child: Child, limit: Duration) -> Result<ExitStatus> {
    let since = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if since.elapsed() > limit {
            let _ = child.kill();
            bail!("no answer in {} seconds", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Pc {
    fn powershell(&self) -> Command {
        let mut command = Command::new("powershell");
        command
            .current_dir(&self.root)
            .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass"]);
        hidden(&mut command);
        command
    }

    fn script(&self) -> Command {
        let mut command = self.powershell();
        command
            .arg("-File")
            .arg(self.root.join("start.ps1"))
            .arg("-Quiet");
        if self.boot {
            command.arg("-Boot");
        }
        command
    }

    fn message(&self) -> PathBuf {
        self.work.join("message.txt")
    }
}

impl System for Pc {
    fn runs(&mut self, app: &Path) -> Result<()> {
        for name in ["freergbd", "freergb"] {
            let program = app.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            let child = hidden(Command::new(&program).arg("--version"))
                .spawn()
                .with_context(|| format!("Windows does not start its {name}"))?;
            ensure!(
                wait(child, CHECK_TIME)?.success(),
                "its {name} does not run"
            );
        }
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        let child = self.script().arg("-Close").spawn()?;
        ensure!(
            wait(child, Duration::from_secs(90))?.success(),
            "it is still running"
        );
        Ok(())
    }

    fn try_start(&mut self) -> Outcome {
        let started = self.work.join("started");
        let _ = std::fs::remove_file(&started);
        let Ok(mut child) = self.script().arg("-Trial").arg(&started).spawn() else {
            return Outcome::Failed;
        };
        loop {
            if started.exists() {
                let _ = std::fs::remove_file(&started);
                return Outcome::Started;
            }
            match child.try_wait() {
                Ok(Some(status)) if status.code() == Some(DID_NOT_START) => return Outcome::Failed,
                Ok(Some(_)) | Err(_) if !started.exists() => return Outcome::Unknown,
                _ => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }

    fn start(&mut self) -> Result<()> {
        self.script().spawn()?;
        Ok(())
    }

    /// At sign-in nobody is asked anything, so the text waits for the next start.
    fn say(&mut self, text: &str) {
        if self.boot {
            let _ = std::fs::write(self.message(), text);
            return;
        }
        let show = "Add-Type -AssemblyName System.Windows.Forms; \
            $front = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true }; \
            $null = [System.Windows.Forms.MessageBox]::Show($front, $env:FREERGB_TEXT, 'freeRGB', 'OK', 'Warning')";
        let _ = self
            .powershell()
            .env("FREERGB_TEXT", text)
            .args(["-Command", show])
            .spawn();
    }
}

fn key() -> Result<VerifyingKey> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(KEY.trim(), &mut bytes)?;
    Ok(VerifyingKey::from_bytes(&bytes)?)
}

fn main() -> Result<()> {
    let exe = std::env::current_exe()?;
    let here = exe.parent().context("no folder")?;
    if !here.join("start.ps1").is_file() && !here.join("update").is_dir() {
        // The copy in `app` must not run while that folder is replaced.
        let starter = here.with_file_name(exe_name());
        ensure!(starter.is_file(), "freeRGB.exe is missing");
        Command::new(starter)
            .args(std::env::args_os().skip(1))
            .spawn()?;
        return Ok(());
    }
    let mut pc = Pc {
        root: here.into(),
        work: here.join("update"),
        boot: std::env::args_os().any(|a| a == "--autostart" || a == "--daemon-only"),
    };
    let settings = std::env::var_os("APPDATA").context("no settings folder")?;
    let folder = Folder {
        root: pc.root.clone(),
        settings: Path::new(&settings).join("freeRGB"),
    };
    let key = key()?;
    // Held until this program ends.
    let _turn = my_turn(&pc.work);
    if let Err(error) = folder.run(&mut pc, &key) {
        let text = format!("freeRGB could not be updated: {error:#}");
        folder.log(&text);
        let _ = pc.start();
        pc.say(&text);
    } else if !pc.boot {
        if let Ok(text) = std::fs::read_to_string(pc.message()) {
            let _ = std::fs::remove_file(pc.message());
            pc.say(&text);
        }
    }
    Ok(())
}

fn exe_name() -> String {
    format!("freeRGB{}", std::env::consts::EXE_SUFFIX)
}

/// Two starts at once must not both update.
fn my_turn(work: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(work).ok()?;
    let file = std::fs::File::create(work.join("lock")).ok()?;
    let since = Instant::now();
    while file.try_lock().is_err() && since.elapsed() < TURN {
        std::thread::sleep(Duration::from_millis(200));
    }
    Some(file)
}
