//! Translations shared with the former web app: the same locale files
//! (`crates/freergb-gui/locales/*.json`, same keys). Only languages whose
//! script the embedded fonts cover (Latin, Cyrillic, Greek) are offered;
//! everything else falls back to English. `FREERGB_LANG` overrides the
//! system language.

use std::{collections::HashMap, sync::OnceLock};

const LOCALES: &[(&str, &str)] = &[
    ("bg", include_str!("../locales/bg.json")),
    ("ca", include_str!("../locales/ca.json")),
    ("cs", include_str!("../locales/cs.json")),
    ("da", include_str!("../locales/da.json")),
    ("de", include_str!("../locales/de.json")),
    ("el", include_str!("../locales/el.json")),
    ("en", include_str!("../locales/en.json")),
    ("es", include_str!("../locales/es.json")),
    ("et", include_str!("../locales/et.json")),
    ("fi", include_str!("../locales/fi.json")),
    ("fil", include_str!("../locales/fil.json")),
    ("fr", include_str!("../locales/fr.json")),
    ("ga", include_str!("../locales/ga.json")),
    ("hr", include_str!("../locales/hr.json")),
    ("hu", include_str!("../locales/hu.json")),
    ("id", include_str!("../locales/id.json")),
    ("it", include_str!("../locales/it.json")),
    ("lt", include_str!("../locales/lt.json")),
    ("lv", include_str!("../locales/lv.json")),
    ("ms", include_str!("../locales/ms.json")),
    ("mt", include_str!("../locales/mt.json")),
    ("nb", include_str!("../locales/nb.json")),
    ("nl", include_str!("../locales/nl.json")),
    ("pl", include_str!("../locales/pl.json")),
    ("pt-BR", include_str!("../locales/pt-BR.json")),
    ("pt-PT", include_str!("../locales/pt-PT.json")),
    ("ro", include_str!("../locales/ro.json")),
    ("ru", include_str!("../locales/ru.json")),
    ("sk", include_str!("../locales/sk.json")),
    ("sl", include_str!("../locales/sl.json")),
    ("sr", include_str!("../locales/sr.json")),
    ("sv", include_str!("../locales/sv.json")),
    ("sw", include_str!("../locales/sw.json")),
    ("tr", include_str!("../locales/tr.json")),
    ("uk", include_str!("../locales/uk.json")),
    ("vi", include_str!("../locales/vi.json")),
];

type Table = HashMap<String, String>;

fn parse(json: &str) -> Table {
    serde_json::from_str(json).unwrap_or_default()
}

fn english() -> &'static Table {
    static EN: OnceLock<Table> = OnceLock::new();
    EN.get_or_init(|| parse(include_str!("../locales/en.json")))
}

/// Picks the best locale for a BCP-47 tag such as `de-AT` or `pt_BR.UTF-8`.
fn pick(tag: &str) -> Option<&'static str> {
    let tag = tag.split('.').next()?.replace('_', "-");
    let exact = LOCALES.iter().find(|(l, _)| l.eq_ignore_ascii_case(&tag));
    let base = tag.split('-').next()?;
    exact
        .or_else(|| LOCALES.iter().find(|(l, _)| l.eq_ignore_ascii_case(base)))
        .or_else(|| {
            LOCALES
                .iter()
                .find(|(l, _)| l.split('-').next() == Some(base))
        })
        .map(|(_, json)| *json)
}

fn current() -> &'static Table {
    static CURRENT: OnceLock<Table> = OnceLock::new();
    CURRENT.get_or_init(|| {
        std::env::var("FREERGB_LANG")
            .ok()
            .or_else(sys_locale::get_locale)
            .and_then(|tag| pick(&tag))
            .map(parse)
            .unwrap_or_default()
    })
}

/// Translated text for `key`, English if missing, the key itself as last resort.
pub fn t(key: &str) -> String {
    current()
        .get(key)
        .or_else(|| english().get(key))
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

/// [`t`] with `{name}` placeholders filled in.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    args.iter()
        .fold(t(key), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_regional_and_base_locales() {
        assert!(pick("de_DE.UTF-8").is_some());
        assert!(pick("pt-BR").is_some());
        assert!(pick("pt").is_some());
        assert!(pick("fr").is_some());
        assert_eq!(pick("fr-FR"), pick("fr"));
        assert!(pick("ja-JP").is_none());
    }

    #[test]
    fn every_offered_locale_parses() {
        for (lang, json) in LOCALES {
            assert!(!parse(json).is_empty(), "{lang}");
        }
    }

    #[test]
    fn placeholders_are_filled() {
        assert!(tf("market.installedCount", &[("n", "3")]).contains("3"));
    }
}
