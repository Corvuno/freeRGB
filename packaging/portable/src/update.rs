//! Puts a newer package in place of the version in the folder, and puts the old
//! one back when the new one does not start.

use crate::package::{self, Package, PARTS};
use anyhow::{Context, Result};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Virus scanners hold on to new files for a moment.
const TRIES: u32 = 40;
const PAUSE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The service answers and the window is open.
    Started,
    Failed,
    /// Somebody said no to a question, or the PC went off.
    Unknown,
}

/// What the update needs from Windows and from the version in the folder.
pub trait System {
    /// Whether the programs in this `app` folder run on this PC.
    fn runs(&mut self, app: &Path) -> Result<()>;
    /// Closes a running freeRGB, which saves its settings first.
    fn close(&mut self) -> Result<()>;
    /// Starts the version in the folder and waits until that is decided.
    fn try_start(&mut self) -> Outcome;
    /// Starts the version in the folder.
    fn start(&mut self) -> Result<()>;
    fn say(&mut self, text: &str);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    /// Parts of both versions are in the folder.
    Swapping,
    /// The new version is in place and has not been seen running yet.
    Trial,
}

#[derive(Debug, Serialize, Deserialize)]
struct State {
    phase: Phase,
    /// Which parts the old version had.
    had: Vec<String>,
    from: String,
    to: String,
    package: String,
}

pub struct Folder {
    pub root: PathBuf,
    /// Where freeRGB keeps its settings.
    pub settings: PathBuf,
}

impl Folder {
    pub fn work(&self) -> PathBuf {
        self.root.join("update")
    }

    /// Called for every start: installs what there is to install, then starts.
    pub fn run(&self, system: &mut dyn System, key: &VerifyingKey) -> Result<()> {
        let news = match self.state() {
            Some(state) if state.phase == Phase::Trial => return self.trial(system, &state),
            Some(state) => {
                self.log("the last update was cut off, going back first");
                self.go_back(&state)?;
                self.install(system, key)
            }
            None => self.install(system, key),
        };
        let text = match news {
            Ok(None) => None,
            Ok(Some(state)) => return self.trial(system, &state),
            Err(error) => Some(format!("{error:#}")),
        };
        system.start()?;
        if let Some(text) = text {
            self.log(&text);
            system.say(&text);
        }
        Ok(())
    }

    fn install(&self, system: &mut dyn System, key: &VerifyingKey) -> Result<Option<State>> {
        let _ = remove(&self.work().join("old"));
        let Some((zip, mut package)) = self.find(key)? else {
            return Ok(None);
        };
        let name = package.manifest.name.clone();
        let old = package::installed(&self.root).map_or("the version before".into(), |m| m.name);
        self.log(&format!("installing {name} from {}", zip.display()));

        // Everything that can be wrong with the package shows before anything is closed.
        let new = self.work().join("new");
        remove(&new)?;
        fs::create_dir_all(&new)?;
        let ready = package
            .unpack(&new)
            .and_then(|()| system.runs(&new.join("app")));
        if let Err(error) = ready {
            let _ = remove(&new);
            self.refuse(&identity(&zip));
            return Err(error.context(format!(
                "{name} was not installed, and {old} is still in place"
            )));
        }
        system
            .close()
            .with_context(|| format!("{name} was not installed, because freeRGB did not close"))?;
        let kept = self.work().join("settings");
        remove(&kept)?;
        if self.settings.is_dir() {
            copy_folder(&self.settings, &kept).context("the settings could not be backed up")?;
        }
        let state = State {
            phase: Phase::Swapping,
            had: PARTS
                .iter()
                .filter(|p| self.root.join(p).exists())
                .map(|p| p.to_string())
                .collect(),
            from: old,
            to: name,
            package: identity(&zip),
        };
        self.save(&state)?;
        if let Err(error) = self.swap(&new) {
            self.go_back(&state)?;
            return Err(error.context(format!(
                "{} was not installed, and {} is still in place",
                state.to, state.from
            )));
        }
        let state = State {
            phase: Phase::Trial,
            ..state
        };
        self.save(&state)?;
        Ok(Some(state))
    }

    fn swap(&self, new: &Path) -> Result<()> {
        let old = self.work().join("old");
        remove(&old)?;
        fs::create_dir_all(&old)?;
        for part in PARTS {
            replace(&self.root.join(part), &old.join(part))?;
            replace(&new.join(part), &self.root.join(part))?;
        }
        Ok(())
    }

    fn trial(&self, system: &mut dyn System, state: &State) -> Result<()> {
        match system.try_start() {
            Outcome::Unknown => Ok(()),
            Outcome::Started => {
                self.log(&format!("{} runs", state.to));
                fs::remove_file(self.work().join("state.json"))?;
                let _ = remove(&self.work().join("new"));
                // The rest goes at the next start: this program is in there.
                let _ = remove(&self.work().join("old"));
                Ok(())
            }
            Outcome::Failed => {
                let _ = system.close();
                self.refuse(&state.package);
                self.go_back(state)?;
                let kept = self.work().join("settings");
                if kept.is_dir() {
                    copy_folder(&kept, &self.settings)?;
                }
                system.start()?;
                let text = format!(
                    "{} did not start, so {} is back, with your settings from before.",
                    state.to, state.from
                );
                self.log(&text);
                system.say(&text);
                Ok(())
            }
        }
    }

    /// Can be cut off and done again at any point.
    fn go_back(&self, state: &State) -> Result<()> {
        let (old, bad) = (self.work().join("old"), self.work().join("bad"));
        remove(&bad)?;
        fs::create_dir_all(&bad)?;
        for part in PARTS {
            let place = self.root.join(part);
            let had = state.had.iter().any(|p| p == part);
            // Not in `old` means that it never left.
            if !had || old.join(part).exists() {
                let aside = bad.join(part);
                remove(&aside)?;
                replace(&place, &aside)?;
                replace(&old.join(part), &place)?;
            }
        }
        fs::remove_file(self.work().join("state.json"))?;
        let _ = remove(&bad);
        let _ = remove(&old);
        let _ = remove(&self.work().join("new"));
        Ok(())
    }

    /// The newest package in the folder or beside it that is newer than this version.
    fn find(&self, key: &VerifyingKey) -> Result<Option<(PathBuf, Package)>> {
        let current = package::installed(&self.root).map_or(0, |m| m.build);
        let refused = fs::read_to_string(self.refused()).unwrap_or_default();
        let mut best: Option<(PathBuf, Package)> = None;
        let mut problem = None;
        let places = [Some(self.root.as_path()), self.root.parent()];
        for zip in places.into_iter().flatten().flat_map(zips) {
            let identity = identity(&zip);
            if refused.lines().any(|line| line == identity) {
                continue;
            }
            match Package::open(&zip, key) {
                Ok(Some(package)) => {
                    let least = best.as_ref().map_or(current, |b| b.1.manifest.build);
                    if package.manifest.build > least {
                        best = Some((zip, package));
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    problem = Some((identity, zip, error));
                }
            }
        }
        match (best, problem) {
            (None, Some((identity, zip, error))) => {
                self.refuse(&identity);
                let name = zip.file_name().unwrap_or_default().to_string_lossy();
                Err(error.context(format!("{name} was not installed")))
            }
            (best, _) => Ok(best),
        }
    }

    fn refused(&self) -> PathBuf {
        self.work().join("refused.txt")
    }

    /// Says no to this file once, not at every start.
    fn refuse(&self, identity: &str) {
        append(&self.refused(), identity);
    }

    fn state(&self) -> Option<State> {
        serde_json::from_slice(&fs::read(self.work().join("state.json")).ok()?).ok()
    }

    fn save(&self, state: &State) -> Result<()> {
        let path = self.work().join("state.json");
        let next = path.with_extension("next");
        let mut file = fs::File::create(&next)?;
        file.write_all(&serde_json::to_vec(state)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(next, path)?;
        Ok(())
    }

    pub fn log(&self, text: &str) {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        append(&self.work().join("log.txt"), &format!("{seconds} {text}"));
    }
}

fn append(path: &Path, line: &str) {
    let _ = path.parent().map(fs::create_dir_all);
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn zips(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            name.starts_with("freergb") && name.ends_with(".zip") && path.is_file()
        })
        .collect()
}

/// Tells a new copy of a file from the one that was refused.
fn identity(zip: &Path) -> String {
    let (size, changed) = fs::metadata(zip).map_or((0, 0), |m| {
        let changed = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        (m.len(), changed.map_or(0, |d| d.as_secs()))
    });
    format!("{size} {changed} {}", zip.display())
}

fn retry(mut action: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 1..TRIES {
        match action() {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(PAUSE)
            }
            other => return other,
        }
    }
    action()
}

/// Moves a file or folder that may not exist to a place where nothing is.
fn replace(from: &Path, to: &Path) -> Result<()> {
    if from.exists() {
        #[cfg(test)]
        cut::here();
        retry(|| fs::rename(from, to)).with_context(|| format!("{} is in use", from.display()))?;
    }
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    let result = if path.is_dir() {
        fs::remove_dir_all(path)
    } else if path.exists() {
        fs::remove_file(path)
    } else {
        Ok(())
    };
    result.with_context(|| format!("{} cannot be removed", path.display()))
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Pulls the plug after a number of moves.
#[cfg(test)]
mod cut {
    use super::{Folder, System, VerifyingKey};
    use std::cell::Cell;

    thread_local!(static LEFT: Cell<Option<u32>> = const { Cell::new(None) });

    pub fn here() {
        if let Some(left) = LEFT.get() {
            if left == 0 {
                LEFT.set(None);
                std::panic::resume_unwind(Box::new("power off"));
            }
            LEFT.set(Some(left - 1));
        }
    }

    impl Folder {
        pub fn run_until(&self, system: &mut dyn System, key: &VerifyingKey, moves: u32) {
            LEFT.set(Some(moves));
            let run = std::panic::AssertUnwindSafe(|| self.run(system, key).unwrap());
            let _ = std::panic::catch_unwind(run);
            LEFT.set(None);
        }
    }
}
