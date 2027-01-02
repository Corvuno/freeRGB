//! A copy that runs from its own folder instead of being installed. Such a
//! folder has `freeRGB.exe`, which prepares and starts everything with
//! `start.ps1`, and the other programs in `app`.

use std::path::{Path, PathBuf};

/// The folder that this program belongs to, if it is such a copy.
pub fn folder() -> Option<PathBuf> {
    folder_of(&std::env::current_exe().ok()?)
}

fn folder_of(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?.parent()?;
    let complete = ["start.ps1", "freeRGB.exe"]
        .iter()
        .all(|name| folder.join(name).is_file());
    complete.then(|| folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_with_the_starter_is_portable() {
        let root = std::env::temp_dir().join(format!("freergb-portable-{}", std::process::id()));
        let program = root.join("app").join("freergb-gui.exe");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("freeRGB.exe"), "").unwrap();
        assert_eq!(folder_of(&program), None);
        std::fs::write(root.join("start.ps1"), "").unwrap();
        assert_eq!(folder_of(&program), Some(root.clone()));
        assert_eq!(folder_of(&root.join("freeRGB.exe")), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
