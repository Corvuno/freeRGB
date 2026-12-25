//! Repairs settings files before they are read. A power cut can leave a file
//! empty or full of zeros although it was replaced by a rename. Such a file
//! would be ignored, and the next change would overwrite it with defaults.

use std::path::Path;

/// Files a user puts work into. Not here: consent, unlocks and assigned fans,
/// which must fall back to the careful default instead of an older choice.
const FILES: &[&str] = &[
    "state.json",
    "control.json",
    "device-macros.json",
    "keyboard-reactive.json",
    "cooling-channel-bindings.json",
    "cooling-profiles.json",
    "mainboard-rgb.json",
    "openrgb.json",
    "network.json",
    "screen-capture.json",
    crate::automation::RULES_FILE,
    crate::automation::HOTKEYS_FILE,
];
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn intact(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde::de::IgnoredAny>(bytes).is_ok()
}

fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    std::fs::read(path)
}

/// Copies every intact file to `<file>.bak`. A damaged one is kept as
/// `<file>.damaged` and replaced by its copy from the last start.
pub fn repair(directory: &Path) {
    for name in FILES {
        let path = directory.join(name);
        let backup = directory.join(format!("{name}.bak"));
        let Ok(bytes) = read(&path) else { continue };
        let result = if intact(&bytes) {
            if read(&backup).is_ok_and(|old| old == bytes) {
                continue;
            }
            crate::gpu_cooling::durable_write(&backup, &bytes)
        } else {
            let kept = std::fs::rename(&path, directory.join(format!("{name}.damaged")));
            match read(&backup) {
                Ok(old) if intact(&old) => {
                    tracing::warn!(name, "damaged settings file replaced by the last good copy");
                    kept.and_then(|()| crate::gpu_cooling::durable_write(&path, &old))
                }
                _ => {
                    tracing::warn!(name, "damaged settings file set aside");
                    kept
                }
            }
        };
        if let Err(error) = result {
            tracing::warn!(name, %error, "settings file not secured");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{load, save, State};

    #[test]
    fn a_file_emptied_by_a_power_cut_comes_back_from_the_last_start() {
        let dir = std::env::temp_dir().join(format!("freergb-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state.json");
        let state = State {
            brightness: 0.25,
            ..State::default()
        };
        save(&path, &state).unwrap();
        std::fs::write(dir.join("onboarding.json"), "{}").unwrap();
        repair(&dir);
        for damaged in [&b""[..], &[0; 64], b"{\"effect\":"] {
            std::fs::write(&path, damaged).unwrap();
            std::fs::write(dir.join("onboarding.json"), damaged).unwrap();
            repair(&dir);
            assert_eq!(load(&path), state);
            assert_eq!(
                std::fs::read(dir.join("state.json.damaged")).unwrap(),
                damaged
            );
        }
        assert!(
            !dir.join("onboarding.json.bak").exists(),
            "consent is never restored"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
