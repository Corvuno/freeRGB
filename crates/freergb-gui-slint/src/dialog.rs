//! The system's file dialogs. They block, so call them off the UI thread.

use std::path::PathBuf;
use std::process::Command;

/// What is being picked; `name` is the suggestion when saving.
pub struct Request<'a> {
    pub title: &'a str,
    /// Label of the `*.json` filter on Windows.
    pub filter: &'a str,
    pub save: Option<&'a str>,
    /// File ending, without the dot.
    pub kind: &'a str,
    /// Windows folder to start in, relative to `Program Files (x86)`.
    pub start: &'a str,
}

impl<'a> Request<'a> {
    /// A `*.json` file of freeRGB, to open or to save under `name`.
    pub fn json(title: &'a str, name: Option<&'a str>) -> Self {
        Self {
            title,
            filter: "freeRGB",
            save: name,
            kind: "json",
            start: "",
        }
    }
}

/// Chosen path; `None` if the dialog was closed, `Err` if there is no dialog.
pub fn choose(request: &Request) -> Result<Option<PathBuf>, ()> {
    let picked = |command: &mut Command| {
        let output = command.output().ok()?;
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Some((output.status.success() && !path.is_empty()).then(|| PathBuf::from(path)))
    };
    if cfg!(windows) {
        let mut command = Command::new("powershell");
        command
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command"])
            .arg(
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
                 Add-Type -AssemblyName System.Windows.Forms; \
                 if ($env:FREERGB_SAVE) { $d = New-Object System.Windows.Forms.SaveFileDialog; \
                 $d.FileName = $env:FREERGB_SAVE; $d.DefaultExt = $env:FREERGB_KIND } \
                 else { $d = New-Object System.Windows.Forms.OpenFileDialog }; \
                 $d.Title = $env:FREERGB_TEXT; $d.Filter = $env:FREERGB_FILTER + ' (*.' + $env:FREERGB_KIND + ')|*.' + $env:FREERGB_KIND; \
                 if ($env:FREERGB_START) { \
                 $p = Join-Path ${env:ProgramFiles(x86)} $env:FREERGB_START; \
                 if (Test-Path $p) { $d.InitialDirectory = $p } }; \
                 $w = New-Object System.Windows.Forms.Form -Property @{TopMost = $true}; \
                 if ($d.ShowDialog($w) -eq 'OK') { [Console]::Out.Write($d.FileName) }",
            )
            .env("FREERGB_TEXT", request.title)
            .env("FREERGB_KIND", request.kind)
            .env("FREERGB_FILTER", request.filter)
            .env("FREERGB_SAVE", request.save.unwrap_or_default())
            .env("FREERGB_START", request.start);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        return picked(&mut command).ok_or(());
    }
    let mut zenity = Command::new("zenity");
    let pattern = format!("*.{}", request.kind);
    zenity
        .args(["--file-selection", &format!("--file-filter={pattern}")])
        .arg(format!("--title={}", request.title));
    if let Some(name) = request.save {
        zenity.args(["--save", "--confirm-overwrite"]);
        zenity.arg(format!("--filename={name}"));
    }
    picked(&mut zenity)
        .or_else(|| {
            let mut command = Command::new("kdialog");
            command.args(["--title", request.title]);
            match request.save {
                Some(name) => command.args(["--getsavefilename", name, &pattern]),
                None => command.args(["--getopenfilename", ".", &pattern]),
            };
            picked(&mut command)
        })
        .ok_or(())
}
