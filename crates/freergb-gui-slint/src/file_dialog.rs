//! The file dialogs of the system. They block, so call them on a thread.

use std::path::{Path, PathBuf};
use std::process::Command;

/// No dialog could be shown.
pub struct Unavailable;

/// A JSON file to open; `None` if the dialog was closed. `kind` names the files
/// and `folder` is where the dialog starts, if it exists.
pub fn open(
    title: &str,
    kind: &str,
    folder: Option<&Path>,
) -> Result<Option<PathBuf>, Unavailable> {
    let mut zenity = Command::new("zenity");
    zenity.args(["--file-selection", "--file-filter=*.json"]);
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", title, "--getopenfilename", ".", "*.json"]);
    show("OpenFileDialog", title, kind, folder, "", zenity, kdialog)
}

/// Where to save a JSON file that is called `name` unless the user renames it.
pub fn save(title: &str, kind: &str, name: &str) -> Result<Option<PathBuf>, Unavailable> {
    let mut zenity = Command::new("zenity");
    zenity.args(["--file-selection", "--save", "--confirm-overwrite"]);
    zenity.arg(format!("--filename={name}"));
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", title, "--getsavefilename", name, "*.json"]);
    show("SaveFileDialog", title, kind, None, name, zenity, kdialog)
}

fn show(
    dialog: &str,
    title: &str,
    kind: &str,
    folder: Option<&Path>,
    name: &str,
    mut zenity: Command,
    mut kdialog: Command,
) -> Result<Option<PathBuf>, Unavailable> {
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
                 $d = New-Object \"System.Windows.Forms.$env:FREERGB_DIALOG\"; \
                 $d.Title = $env:FREERGB_TEXT; $d.Filter = \"$env:FREERGB_KIND (*.json)|*.json\"; \
                 $d.FileName = $env:FREERGB_NAME; \
                 if ($env:FREERGB_FOLDER -and (Test-Path $env:FREERGB_FOLDER)) \
                 { $d.InitialDirectory = $env:FREERGB_FOLDER }; \
                 $w = New-Object System.Windows.Forms.Form -Property @{TopMost = $true}; \
                 if ($d.ShowDialog($w) -eq 'OK') { [Console]::Out.Write($d.FileName) }",
            )
            .env("FREERGB_DIALOG", dialog)
            .env("FREERGB_TEXT", title)
            .env("FREERGB_KIND", kind)
            .env("FREERGB_NAME", name)
            .env(
                "FREERGB_FOLDER",
                folder.map(Path::as_os_str).unwrap_or_default(),
            );
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        return picked(&mut command).ok_or(Unavailable);
    }
    picked(zenity.arg(format!("--title={title}")))
        .or_else(|| picked(&mut kdialog))
        .ok_or(Unavailable)
}
