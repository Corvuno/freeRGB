//! Named layouts: where every device sits on the effect canvas, how it is
//! turned and what is wired to the headers of a motherboard, without effect or
//! brightness.
//!
//! Each layout is `<layouts dir>/<name>.json`. Names follow the profile rules,
//! so a name can never escape the directory.

use crate::profiles::validate_name;
use freergb_core::{Block, Orientation, Region};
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
    /// LEDs placed apart from the rest of their device.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blocks: BTreeMap<String, Block>,
    /// The headers with everything wired to them, by controller.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, Vec<crate::mainboard_rgb::Header>>,
    /// Only the places of the parts, by `controller/header/part`, as written by
    /// earlier versions.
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
    placement.validate().map_err(corrupt)?;
    Ok(placement)
}

/// Stands for the serial number in a layout that is given to someone else.
const ANY: &str = "*";

/// The model in a device id such as `hid:0b05:19af:serial`.
fn model(id: &str) -> Option<&str> {
    let (model, _) = id.rsplit_once(':')?;
    (model.split(':').count() >= 3).then_some(model)
}

impl Placement {
    /// The places of the parts on the headers, as in `parts`.
    fn part_places(&self) -> BTreeMap<String, crate::mainboard_rgb::Place> {
        let mut places = BTreeMap::new();
        for (key, headers) in &self.headers {
            for (h, header) in headers.iter().enumerate() {
                for (p, part) in header.parts.iter().enumerate() {
                    let place = crate::mainboard_rgb::Place {
                        region: part.region,
                        orientation: part.orientation,
                    };
                    places.insert(format!("{key}/{h}/{p}"), place);
                }
            }
        }
        places
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.regions.values().any(|r| !r.is_valid()) {
            return Err("invalid device region".into());
        }
        if self.blocks.values().any(|b| !b.region.is_valid()) {
            return Err("invalid region of a block".into());
        }
        crate::mainboard_rgb::Settings {
            controllers: self.headers.clone(),
            ..Default::default()
        }
        .validate()
    }

    /// Without serial numbers, so that it fits the same models on another PC.
    pub fn shared(mut self) -> Self {
        fn strip<T>(map: BTreeMap<String, T>) -> BTreeMap<String, T> {
            let shared = |id: String| model(&id).map(|m| format!("{m}:{ANY}")).unwrap_or(id);
            map.into_iter().map(|(id, v)| (shared(id), v)).collect()
        }
        self.regions = strip(self.regions);
        self.orientations = strip(self.orientations);
        self.blocks = strip(self.blocks);
        self
    }

    /// Gives the places of a model to the `connected` devices of that model.
    pub fn resolved(mut self, connected: &[String]) -> Self {
        fn fill<T: Clone>(map: &mut BTreeMap<String, T>, connected: &[String]) {
            for id in connected {
                let any = model(id).and_then(|m| map.get(&format!("{m}:{ANY}")).cloned());
                if let Some(value) = any {
                    map.entry(id.clone()).or_insert(value);
                }
            }
            map.retain(|id, _| !id.ends_with(ANY));
        }
        fill(&mut self.regions, connected);
        fill(&mut self.orientations, connected);
        fill(&mut self.blocks, connected);
        self
    }
}

/// How the devices were placed before the latest changes.
#[derive(Default)]
pub struct History(Vec<Step>);

struct Step {
    before: Placement,
    /// The change was the loading of a layout, which replaces the headers too.
    loaded: bool,
}

impl History {
    const MOST: usize = 100;

    pub fn push(&mut self, before: Placement, loaded: bool) {
        // A click that moved nothing is no step.
        let same = |s: &Step| s.before == before && s.loaded == loaded;
        if self.0.last().is_some_and(same) {
            return;
        }
        if self.0.len() == Self::MOST {
            self.0.remove(0);
        }
        self.0.push(Step { before, loaded });
    }

    /// Whether going back changes something.
    pub fn is_useful(&self, now: &Placement) -> bool {
        self.0.iter().any(|s| s.goes_back(now).is_some())
    }

    /// The placement to go back to. Steps that changed nothing are skipped.
    pub fn pop(&mut self, now: &Placement) -> Option<Placement> {
        while let Some(step) = self.0.pop() {
            if let Some(before) = step.goes_back(now) {
                return Some(before);
            }
        }
        None
    }

    /// The headers were set up anew, which going back must not undo.
    pub fn keep_headers(&mut self) {
        let last = self.0.iter().rposition(|s| s.loaded);
        self.0.drain(..last.map_or(0, |i| i + 1));
    }
}

impl Step {
    /// What changes when `now` goes back to this step; `None` for nothing.
    fn goes_back(&self, now: &Placement) -> Option<Placement> {
        let mut before = self.before.clone();
        if !self.loaded {
            before.parts = before.part_places();
            before.headers.clear();
        }
        let places = (&before.regions, &before.orientations, &before.blocks);
        let same = places == (&now.regions, &now.orientations, &now.blocks)
            && if self.loaded {
                before.headers == now.headers
            } else {
                before.parts == now.part_places()
            };
        (!same).then_some(before)
    }
}

pub fn delete(dir: &Path, name: &str) -> Result<(), LayoutStoreError> {
    std::fs::remove_file(path(dir, name)?).map_err(|e| not_found(e, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_layout_has_no_serial_numbers_and_fits_the_same_models() {
        let region = |x| Region {
            x,
            w: 0.2,
            ..Region::FULL
        };
        let own = Placement {
            regions: [
                ("hid:0b05:19af:SECRET".to_owned(), region(0.1)),
                ("ram:71".to_owned(), region(0.3)),
            ]
            .into(),
            ..Placement::default()
        };
        let shared = own.shared();
        assert!(!serde_json::to_string(&shared).unwrap().contains("SECRET"));
        let there = ["hid:0b05:19af:OTHER".to_owned(), "hid:1:2:x".to_owned()];
        let here = shared.resolved(&there);
        assert_eq!(here.regions["hid:0b05:19af:OTHER"], region(0.1));
        assert_eq!(here.regions["ram:71"], region(0.3));
        assert_eq!(here.regions.len(), 2);
    }

    #[test]
    fn going_back_moves_parts_but_keeps_what_was_set_on_their_header() {
        let header = |x: f32, name: &str| {
            let json = serde_json::json!({
                "leds": 12, "name": name,
                "parts": [{ "kind": "fan", "name": "Fan", "leds": 12, "region": { "x": x, "y": 0.0, "w": 0.2, "h": 0.2 } }],
            });
            serde_json::from_value::<crate::mainboard_rgb::Header>(json).unwrap()
        };
        let board = |x, name| Placement {
            headers: [("0b05:19af".to_owned(), vec![header(x, name)])].into(),
            ..Placement::default()
        };
        let mut history = History::default();
        history.push(board(0.1, "old"), false);
        // A click without a move, twice.
        history.push(board(0.5, "old"), false);
        history.push(board(0.5, "old"), false);
        let now = board(0.5, "new");
        assert!(history.is_useful(&now));
        let back = history.pop(&now).unwrap();
        assert!(back.headers.is_empty(), "the header keeps its settings");
        assert_eq!(back.parts["0b05:19af/0/0"].region.x, 0.1);
        assert!(!history.is_useful(&now) && history.pop(&now).is_none());

        history.push(board(0.1, "old"), true);
        history.push(board(0.2, "old"), false);
        history.keep_headers();
        assert!(history.pop(&now).unwrap().headers.is_empty());
        assert!(history.pop(&now).is_none());
        history.push(board(0.1, "old"), true);
        assert_eq!(history.pop(&now).unwrap(), board(0.1, "old"));
    }

    #[test]
    fn a_layout_with_invalid_headers_is_refused() {
        let bad = r#"{"headers":{"0b05:19af":[{"leds":60000}]}}"#;
        let bad: Placement = serde_json::from_str(bad).unwrap();
        assert!(bad.validate().is_err());
    }
}
