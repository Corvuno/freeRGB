//! Named layouts: where every device sits on the effect canvas and how it is
//! turned, without effect or brightness.
//!
//! Each layout is `<layouts dir>/<name>.json`. Names follow the profile rules,
//! so a name can never escape the directory.

use crate::profiles::validate_name;
use freergb_core::{Orientation, Region};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    #[serde(default)]
    pub regions: BTreeMap<String, Region>,
    #[serde(default)]
    pub orientations: BTreeMap<String, Orientation>,
    /// Parts on motherboard headers, by `controller/header/part`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<String, crate::mainboard_rgb::Place>,
}

#[derive(Debug, thiserror::Error)]
pub enum LayoutStoreError {
    #[error("invalid layout name {0:?} (1-64 chars: letters, digits, space, '-', '_')")]
    InvalidName(String),
    #[error("layout {0:?} does not exist")]
    NotFound(String),
    #[error("layout {0:?} is invalid: {1}")]
    Corrupt(String, String),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
}

fn path(dir: &Path, name: &str) -> Result<PathBuf, LayoutStoreError> {
    validate_name(name).map_err(|_| LayoutStoreError::InvalidName(name.to_owned()))?;
    Ok(dir.join(format!("{name}.json")))
}

fn not_found(e: std::io::Error, name: &str) -> LayoutStoreError {
    match e.kind() {
        std::io::ErrorKind::NotFound => LayoutStoreError::NotFound(name.to_owned()),
        _ => e.into(),
    }
}

/// Sorted layout names.
pub fn list(dir: &Path) -> Result<Vec<String>, LayoutStoreError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == "json")
                .then(|| p.file_stem()?.to_str().map(str::to_owned))
                .flatten()
        })
        .filter(|n| validate_name(n).is_ok())
        .collect();
    names.sort();
    Ok(names)
}

/// Writes atomically (temp file + rename).
pub fn save(dir: &Path, name: &str, placement: &Placement) -> Result<(), LayoutStoreError> {
    let target = path(dir, name)?;
    std::fs::create_dir_all(dir)?;
    let tmp = target.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(placement).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, target)?;
    Ok(())
}

pub fn load(dir: &Path, name: &str) -> Result<Placement, LayoutStoreError> {
    let text = std::fs::read_to_string(path(dir, name)?).map_err(|e| not_found(e, name))?;
    let corrupt = |why: String| LayoutStoreError::Corrupt(name.to_owned(), why);
    let placement: Placement = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
    if placement.regions.values().any(|r| !r.is_valid()) {
        return Err(corrupt("invalid device region".into()));
    }
    Ok(placement)
}

pub fn delete(dir: &Path, name: &str) -> Result<(), LayoutStoreError> {
    std::fs::remove_file(path(dir, name)?).map_err(|e| not_found(e, name))
}
