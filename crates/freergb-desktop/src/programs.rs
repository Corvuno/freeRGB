//! Programs a user may want to pick for a rule: those with an open window, and
//! those in the start menu. Only names are kept, never paths or window titles.
//!
//! An entry is only useful if its file name is the one the foreground check
//! reports later. Starters whose real program cannot be told are left out; the
//! program itself is listed while it runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// As the start menu calls it, otherwise the file name.
    pub name: String,
    /// File name without a path.
    pub executable: String,
    /// It has a window now.
    pub running: bool,
}

const LIMIT: usize = 2000;

/// Parts of the desktop that own windows but are nothing to switch for.
const SHELL: &[&str] = &[
    "applicationframehost.exe",
    "explorer.exe",
    "gnome-shell",
    "plasmashell",
    "shellexperiencehost.exe",
    "systemsettings.exe",
    "textinputhost.exe",
    "xfce4-panel",
    "xfdesktop",
];

/// Running programs first, then the others, both by name.
pub fn list() -> Vec<Program> {
    merge(installed(), super::platform::windows())
}

fn merge(installed: Vec<(String, String)>, running: Vec<String>) -> Vec<Program> {
    let mut all = BTreeMap::new();
    for (name, executable) in installed {
        all.entry(executable.to_lowercase()).or_insert(Program {
            name,
            executable,
            running: false,
        });
    }
    for executable in running {
        all.entry(executable.to_lowercase())
            .or_insert_with(|| Program {
                name: stem(&executable),
                executable,
                running: false,
            })
            .running = true;
    }
    all.retain(|key, _| !SHELL.contains(&key.as_str()) && !key.starts_with("freergb"));
    let mut list: Vec<_> = all.into_values().collect();
    list.sort_by_cached_key(|p| (!p.running, p.name.to_lowercase()));
    list
}

fn stem(executable: &str) -> String {
    match executable.len().checked_sub(4) {
        Some(end)
            if end > 0
                && executable.is_char_boundary(end)
                && executable[end..].eq_ignore_ascii_case(".exe") =>
        {
            executable[..end].to_owned()
        }
        _ => executable.to_owned(),
    }
}

/// Files with this extension below `folder`, without following links.
fn files(folder: &Path, extension: &str, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if found.len() >= LIMIT {
            return;
        }
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth > 0 {
                files(&path, extension, depth - 1, found);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
        {
            found.push(path);
        }
    }
}

#[cfg(windows)]
fn installed() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for variable in ["APPDATA", "ProgramData"] {
        if let Some(base) = std::env::var_os(variable) {
            let menu = Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs");
            files(&menu, "lnk", 4, &mut found);
        }
    }
    found
        .iter()
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_owned();
            // A link is a few kilobytes at most.
            if std::fs::metadata(path).ok()?.len() > 64 * 1024 {
                return None;
            }
            let program = link_target(&std::fs::read(path).ok()?)?;
            Some((name, program))
        })
        .collect()
}

/// File name of the program a Windows shortcut starts ([MS-SHLLINK], LinkInfo).
#[cfg(any(windows, test))]
fn link_target(link: &[u8]) -> Option<String> {
    let int = |at: usize| -> Option<usize> {
        let bytes = link.get(at..at.checked_add(4)?)?;
        usize::try_from(u32::from_le_bytes(bytes.try_into().ok()?)).ok()
    };
    if int(0)? != 0x4c {
        return None;
    }
    let flags = int(20)?;
    let mut info = 0x4c;
    if flags & 1 != 0 {
        // The list of item identifiers comes first.
        info += 2 + usize::from(u16::from_le_bytes(link.get(76..78)?.try_into().ok()?));
    }
    if flags & 2 == 0 || int(info + 8)? & 1 == 0 {
        return None;
    }
    let path = if int(info + 4)? >= 0x24 {
        let text = link.get(info.checked_add(int(info + 28)?)?..)?;
        let units: Vec<u16> = text
            .as_chunks()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|c| *c != 0)
            .collect();
        String::from_utf16(&units).ok()?
    } else {
        // In an unknown code page, so only plain names are safe.
        let text = link.get(info.checked_add(int(info + 16)?)?..)?;
        let text = text.split(|b| *b == 0).next()?;
        let name = text.rsplit(|b| *b == b'\\').next()?;
        String::from_utf8(name.to_vec())
            .ok()
            .filter(|n| n.is_ascii())?
    };
    let name = path.rsplit('\\').next()?;
    let lower = name.to_ascii_lowercase();
    // Update.exe starts another program, msiexec.exe and the like repair one.
    let helper = lower.starts_with("unins")
        || ["update.exe", "msiexec.exe", "cmd.exe", "rundll32.exe"].contains(&lower.as_str());
    (lower.len() > 4 && lower.ends_with(".exe") && !helper).then(|| name.to_owned())
}

#[cfg(target_os = "linux")]
fn installed() -> Vec<(String, String)> {
    let mut found = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".local/share")));
    let shared = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for base in own.into_iter().chain(std::env::split_paths(&shared)) {
        files(&base.join("applications"), "desktop", 2, &mut found);
    }
    let language = std::env::var("LANG").unwrap_or_default();
    found
        .iter()
        .filter_map(|path| {
            let (name, command) = desktop_entry(&std::fs::read_to_string(path).ok()?, &language)?;
            Some((name, binary(&command)?))
        })
        .collect()
}

/// Name and program of a desktop entry that belongs in a start menu.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(text: &str, language: &str) -> Option<(String, String)> {
    let language = language.split(['.', '@']).next().unwrap_or_default();
    let short = language.split('_').next().unwrap_or_default();
    let entry: BTreeMap<&str, &str> = text
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect();
    // A program in a terminal has no window of its own.
    let on = |key| entry.get(key) == Some(&"true");
    if entry.get("Type") != Some(&"Application")
        || on("NoDisplay")
        || on("Hidden")
        || on("Terminal")
    {
        return None;
    }
    let name = [format!("Name[{language}]"), format!("Name[{short}]")]
        .iter()
        .find_map(|key| entry.get(key.as_str()))
        .or_else(|| entry.get("Name"))?;
    let command = entry.get("Exec")?;
    let command = match command.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => command.split_whitespace().next()?,
    };
    Some(((*name).to_owned(), command.to_owned()))
}

/// The file the kernel will name for `command`, unless it only starts others.
#[cfg(target_os = "linux")]
fn binary(command: &str) -> Option<String> {
    use std::io::Read;
    const STARTERS: &[&str] = &[
        "bash", "busybox", "dash", "electron", "env", "flatpak", "gjs", "java", "node", "perl",
        "python", "ruby", "sh", "snap", "wine",
    ];
    let path = if command.starts_with('/') {
        PathBuf::from(command)
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|folder| folder.join(command))
            .find(|path| path.is_file())?
    };
    let path = path.canonicalize().ok().filter(|path| path.is_file())?;
    let name = path.file_name()?.to_str()?;
    let plain = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if STARTERS.contains(&plain) {
        return None;
    }
    // A script runs under the name of its interpreter.
    let mut magic = [0; 4];
    std::fs::File::open(&path)
        .ok()?
        .read_exact(&mut magic)
        .ok()?;
    (magic == *b"\x7fELF").then(|| name.to_owned())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn installed() -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_programs_come_first_under_their_menu_name() {
        let installed = [
            ("Writer", "writer.exe"),
            ("Blender 4", "blender.exe"),
            ("Safe mode", "BLENDER.exe"),
        ]
        .map(|(n, e)| (n.to_owned(), e.to_owned()))
        .to_vec();
        let running = ["Blender.exe", "Game.EXE", "explorer.exe", "freergb-gui.exe"]
            .map(str::to_owned)
            .to_vec();
        let list: Vec<_> = merge(installed, running)
            .into_iter()
            .map(|p| (p.name, p.executable, p.running))
            .collect();
        let row = |n: &str, e: &str, r| (n.to_owned(), e.to_owned(), r);
        assert_eq!(
            list,
            [
                row("Blender 4", "blender.exe", true),
                row("Game", "Game.EXE", true),
                row("Writer", "writer.exe", false),
            ]
        );
    }

    fn link(path: &str, unicode: bool) -> Vec<u8> {
        let mut link = vec![0; 0x4c];
        link[0] = 0x4c;
        link[20] = 3;
        // An item list of three bytes, which must be skipped.
        link.extend([3, 0, 9, 9, 9]);
        let header: u32 = if unicode { 0x24 } else { 0x1c };
        let mut info = vec![0; header as usize];
        info[4..8].copy_from_slice(&header.to_le_bytes());
        info[8] = 1;
        let at = if unicode { 28 } else { 16 };
        info[at..at + 4].copy_from_slice(&header.to_le_bytes());
        if unicode {
            info.extend(path.encode_utf16().flat_map(u16::to_le_bytes));
            info.extend([0, 0]);
        } else {
            info.extend(path.bytes());
            info.push(0);
        }
        link.extend(info);
        link
    }

    #[test]
    fn shortcuts_name_their_program() {
        for unicode in [false, true] {
            let target = |path| link_target(&link(path, unicode));
            assert_eq!(
                target(r"C:\Games\My Game.exe").as_deref(),
                Some("My Game.exe")
            );
            assert_eq!(target(r"C:\App\Update.exe"), None);
            assert_eq!(target(r"C:\App\unins000.exe"), None);
            assert_eq!(target(r"C:\App\readme.txt"), None);
        }
        assert_eq!(
            link_target(&link(r"C:\Müller.exe", true)).as_deref(),
            Some("Müller.exe")
        );
    }

    #[test]
    fn damaged_shortcuts_are_skipped() {
        let good = link(r"C:\Game.exe", true);
        for length in 0..good.len() {
            let _ = link_target(&good[..length]);
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] = 0xff;
            let _ = link_target(&bad);
        }
    }

    #[test]
    fn desktop_entries_name_their_program() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n\
                    Exec=\"/opt/My App/files\" %U\n[Desktop Action new]\nExec=other\n";
        let (name, command) = desktop_entry(text, "de_DE.UTF-8").unwrap();
        assert_eq!(
            (name.as_str(), command.as_str()),
            ("Dateien", "/opt/My App/files")
        );
        assert_eq!(desktop_entry(text, "fr_FR.UTF-8").unwrap().0, "Files");
        for hidden in ["NoDisplay", "Hidden", "Terminal"] {
            let text = text.replace("Name=", &format!("{hidden}=true\nName="));
            assert_eq!(desktop_entry(&text, ""), None);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn starters_and_scripts_are_not_offered() {
        assert_eq!(binary("/bin/sh"), None);
        assert_eq!(binary("/etc/passwd"), None);
        assert_eq!(binary("missing-program"), None);
        let own = std::env::current_exe().unwrap();
        assert_eq!(
            binary(own.to_str().unwrap()).as_deref(),
            own.file_name().unwrap().to_str()
        );
    }

    #[test]
    fn the_list_of_this_computer_has_file_names_only() {
        for program in list() {
            assert!(
                !program.executable.contains(['/', '\\']),
                "{}",
                program.executable
            );
            #[cfg(windows)]
            assert!(program.executable.to_ascii_lowercase().ends_with(".exe"));
        }
    }
}
