//! German and English texts of the setup. Other languages fall back to
//! English. `FREERGB_LANG` overrides the system language.

use std::collections::HashMap;
use std::sync::OnceLock;

const DE: &str = include_str!("../locales/de.json");
const EN: &str = include_str!("../locales/en.json");

type Table = HashMap<String, String>;

fn is_german(tag: &str) -> bool {
    tag.get(..2).is_some_and(|l| l.eq_ignore_ascii_case("de"))
}

pub fn german() -> bool {
    static GERMAN: OnceLock<bool> = OnceLock::new();
    *GERMAN.get_or_init(|| {
        std::env::var("FREERGB_LANG")
            .ok()
            .or_else(sys_locale::get_locale)
            .is_some_and(|tag| is_german(&tag))
    })
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(if german() { DE } else { EN }).expect("valid embedded catalogue")
    })
}

pub fn t(key: &str) -> String {
    table().get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// Same, with the `{name}` placeholder filled in.
pub fn tf(key: &str, name: &str) -> String {
    t(key).replace("{name}", name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogues_match() {
        let de: Table = serde_json::from_str(DE).unwrap();
        let en: Table = serde_json::from_str(EN).unwrap();
        assert_eq!(de.len(), en.len());
        for (key, text) in &en {
            let other = de.get(key).unwrap_or_else(|| panic!("{key} missing in de"));
            assert_eq!(
                text.contains("{name}"),
                other.contains("{name}"),
                "placeholder of {key}"
            );
        }
    }

    #[test]
    fn every_used_key_exists() {
        let en: Table = serde_json::from_str(EN).unwrap();
        for source in [
            include_str!("../ui/setup.slint"),
            include_str!("main.rs"),
            include_str!("ui.rs"),
            include_str!("platform.rs"),
        ] {
            for prefix in ["t(\"", "tf(\"", "named(\"", "fail(\""] {
                for part in source.split(prefix).skip(1) {
                    let key = part.split('"').next().unwrap_or("");
                    if ["setup.", "step.", "error.", "notice.", "others."]
                        .iter()
                        .any(|p| key.starts_with(p))
                    {
                        assert!(en.contains_key(key), "{key} is missing");
                    }
                }
            }
        }
    }

    #[test]
    fn language_tags() {
        assert!(is_german("de-AT") && is_german("DE"));
        assert!(!is_german("en-US") && !is_german(""));
    }
}
