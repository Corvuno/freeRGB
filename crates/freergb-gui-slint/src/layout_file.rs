//! Saved layouts as files, to give to someone else or to take from them.

use crate::ctx::{on_ui, Ctx};
use crate::dialog::{self, Request};
use crate::i18n::{t, tf};
use serde_json::{json, Value};
use std::path::Path;

/// The local API takes requests up to 256 KiB.
const LIMIT: u64 = 240 * 1024;

pub fn export(ctx: &Ctx, name: &str) {
    let name = name.to_owned();
    let params = json!({ "name": name });
    ctx.call("layouts.export", params, move |ctx, reply| {
        let text = match reply {
            Ok(layout) => format!("{layout:#}"),
            Err(error) => return ctx.fail(&error),
        };
        let title = t("mainboardRgb.mainboardRgb.export");
        std::thread::spawn(move || {
            let saved = match dialog::choose(&Request::json(&title, Some(&format!("{name}.json"))))
            {
                Ok(Some(path)) => std::fs::write(path, text).map_err(|e| e.to_string()),
                Ok(None) => return,
                Err(()) => Err(t("cooling.fancontrol.noDialog")),
            };
            on_ui(move |ctx| match saved {
                Ok(()) => ctx.toast(&tf("layout.savedAs", &[("name", &name)])),
                Err(error) => ctx.toast_error(&error),
            });
        });
    });
}

pub fn import(ctx: &Ctx) {
    let title = t("mainboardRgb.mainboardRgb.import");
    let used: Vec<String> = serde_json::from_value(ctx.slice("layouts")).unwrap_or_default();
    std::thread::spawn(move || {
        let read = match dialog::choose(&Request::json(&title, None)) {
            Ok(Some(path)) => read(&path).map(|layout| (free_name(&path, &used), layout)),
            Ok(None) => return,
            Err(()) => Err(t("cooling.fancontrol.noDialog")),
        };
        on_ui(move |ctx| match read {
            Ok((name, layout)) => {
                let done = tf("layout.savedAs", &[("name", &name)]);
                let params = json!({ "name": name, "layout": layout });
                ctx.act("layouts.import", params, done);
            }
            Err(error) => ctx.toast_error(&error),
        });
    });
}

pub fn read(path: &Path) -> Result<Value, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > LIMIT {
        return Err(t("layout.unreadable"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| t("layout.unreadable"))
}

/// The file name as the service accepts it, numbered if there is one already.
fn free_name(path: &Path, used: &[String]) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_');
    let name: String = stem
        .chars()
        .map(|c| if known(c) { c } else { ' ' })
        .collect();
    let name: String = name.trim().chars().take(50).collect();
    let name = match name.trim() {
        "" => "Layout",
        name => name,
    };
    std::iter::once(name.to_owned())
        .chain((2..).map(|i| format!("{name} {i}")))
        .find(|n| !used.iter().any(|u| u.eq_ignore_ascii_case(n)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imported_layout_gets_a_free_valid_name() {
        let used = ["Mine".to_owned(), "mine 2".to_owned()];
        let name = |path: &str| free_name(Path::new(path), &used);
        assert_eq!(name("/x/Mine.json"), "Mine 3");
        assert_eq!(name("/x/Desk (new).json"), "Desk  new");
        assert_eq!(name("/x/日本.json"), "Layout");
    }
}
