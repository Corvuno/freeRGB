//! Shared JSON catalogues with run-time language switching. Slint falls back
//! to system fonts, so every catalogue is offered regardless of its script.

use std::cell::RefCell;
use std::collections::HashMap;

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

type Table = HashMap<String, String>;

struct State {
    tag: &'static str,
    current: Table,
    english: Table,
}

thread_local! {
    // Used on the UI thread only.
    static STATE: RefCell<State> = RefCell::new(State {
        tag: system_tag(),
        current: table(system_tag()).unwrap_or_default(),
        english: table("en").unwrap_or_default(),
    });
}

fn parse(json: &str) -> Table {
    serde_json::from_str(json).unwrap_or_default()
}

fn table(tag: &str) -> Option<Table> {
    LOCALES
        .iter()
        .find(|(name, _)| *name == tag)
        .map(|(_, json)| parse(json))
}

/// Best catalogue for a BCP-47 or POSIX tag such as `de-AT` or `pt_BR.UTF-8`.
fn pick(tag: &str) -> Option<&'static str> {
    let tag = tag.split('.').next()?.replace('_', "-");
    let base = tag.split('-').next()?;
    let find =
        |matches: &dyn Fn(&str) -> bool| LOCALES.iter().map(|(name, _)| *name).find(|n| matches(n));
    find(&|n| n.eq_ignore_ascii_case(&tag))
        .or_else(|| find(&|n| n.eq_ignore_ascii_case(base)))
        .or_else(|| {
            find(&|n| {
                n.split('-')
                    .next()
                    .is_some_and(|b| b.eq_ignore_ascii_case(base))
            })
        })
}

fn system_tag() -> &'static str {
    std::env::var("FREERGB_LANG")
        .ok()
        .or_else(sys_locale::get_locale)
        .and_then(|tag| pick(&tag))
        .unwrap_or("en")
}

/// Selects a catalogue; `None` follows the system language.
pub fn set_language(tag: Option<&str>) {
    let known = |tag| LOCALES.iter().map(|(name, _)| *name).find(|n| *n == tag);
    let tag = tag.and_then(known).unwrap_or_else(system_tag);
    STATE.with_borrow_mut(|s| {
        s.tag = tag;
        s.current = table(tag).unwrap_or_default();
    });
}

pub fn is_german() -> bool {
    STATE.with_borrow(|s| s.tag == "de")
}

/// Text for `key`, English if untranslated, the key itself as a last resort.
pub fn t(key: &str) -> String {
    STATE.with_borrow(|s| {
        s.current
            .get(key)
            .or_else(|| s.english.get(key))
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    })
}

/// [`t`] with `{name}` placeholders filled in.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    args.iter().fold(t(key), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

/// The language's own name where we know it, else its tag.
pub fn language_name(tag: &str) -> &str {
    match tag {
        "ar" => "العربية",
        "bg" => "Български",
        "bn" => "বাংলা",
        "ca" => "Català",
        "cs" => "Čeština",
        "da" => "Dansk",
        "de" => "Deutsch",
        "el" => "Ελληνικά",
        "en" => "English",
        "es" => "Español",
        "et" => "Eesti",
        "fa" => "فارسی",
        "fi" => "Suomi",
        "fil" => "Filipino",
        "fr" => "Français",
        "ga" => "Gaeilge",
        "he" => "עברית",
        "hi" => "हिन्दी",
        "hr" => "Hrvatski",
        "hu" => "Magyar",
        "id" => "Bahasa Indonesia",
        "it" => "Italiano",
        "ja" => "日本語",
        "ko" => "한국어",
        "lt" => "Lietuvių",
        "lv" => "Latviešu",
        "ms" => "Bahasa Melayu",
        "mt" => "Malti",
        "nb" => "Norsk bokmål",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt-BR" => "Português (Brasil)",
        "pt-PT" => "Português (Portugal)",
        "ro" => "Română",
        "ru" => "Русский",
        "sk" => "Slovenčina",
        "sl" => "Slovenščina",
        "sr" => "Српски",
        "sv" => "Svenska",
        "sw" => "Kiswahili",
        "ta" => "தமிழ்",
        "te" => "తెలుగు",
        "th" => "ไทย",
        "tr" => "Türkçe",
        "uk" => "Українська",
        "ur" => "اردو",
        "vi" => "Tiếng Việt",
        "zh-Hans" | "zh-CN" => "简体中文",
        "zh-Hant" | "zh-TW" => "繁體中文",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_exact_regional_and_base_catalogues() {
        assert_eq!(pick("de_DE.UTF-8"), Some("de"));
        assert_eq!(pick("pt-BR"), Some("pt-BR"));
        assert!(pick("pt").is_some_and(|t| t.starts_with("pt")));
        assert_eq!(pick("fr-FR"), Some("fr"));
        assert_eq!(pick("xx"), None);
    }

    #[test]
    fn every_catalogue_parses() {
        for (tag, json) in LOCALES {
            assert!(!parse(json).is_empty(), "{tag}");
        }
    }

    #[test]
    fn every_key_used_in_the_ui_exists() {
        let english = table("en").unwrap();
        let ui = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
        for entry in std::fs::read_dir(ui).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "slint") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for start in ["Tr.t(\"", "Tr.named(\""] {
                for part in text.split(start).skip(1) {
                    let key = part.split('"').next().unwrap();
                    assert!(english.contains_key(key), "{key} in {}", path.display());
                }
            }
        }
    }

    /// Only keys with a dot written directly into a call can be checked.
    #[test]
    fn every_literal_key_used_in_rust_exists() {
        fn scan(dir: &std::path::Path, english: &HashMap<String, String>, seen: &mut usize) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    scan(&path, english, seen);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for part in text.split('"').skip(1) {
                    let area = part.split('.').next().unwrap();
                    let is_key = matches!(area, "cooling" | "monitoring" | "validation")
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b));
                    // JSON-RPC methods of the daemon look the same.
                    if is_key
                        && !freergb_session::queue::ALLOWED.contains(&part)
                        && part.contains('.')
                    {
                        assert!(english.contains_key(part), "{part} in {}", path.display());
                        *seen += 1;
                    }
                }
            }
        }
        let mut seen = 0;
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        scan(source.as_ref(), &table("en").unwrap(), &mut seen);
        assert!(seen > 50, "only {seen} keys found");
    }
}
