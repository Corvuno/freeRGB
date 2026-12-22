//! Window preferences (language, theme) and the shared update preference.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Same folder as the other freeRGB clients.
pub fn config_root() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("freeRGB"));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|p| p.join("freergb"))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Catalogue tag; `None` follows the system.
    pub language: Option<String>,
    /// 0 system, 1 light, 2 dark.
    pub theme: i32,
}

pub fn read<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    config_root()
        .and_then(|root| std::fs::read_to_string(root.join(name)).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn write<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let root = config_root().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join(name), serde_json::to_string_pretty(value)?)
}
