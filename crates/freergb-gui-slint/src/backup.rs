//! All settings in one file: save, look inside, load, take back. The daemon
//! reads and writes the file (`backup.*`); this only picks it and shows it.

use crate::ctx::{on_ui, Ctx};
use crate::dialog;
use crate::i18n::{t, tf};
use crate::ui::{Backup, BackupRow, Settings};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The file being shown, with the digest it had.
type Shown = Rc<RefCell<Option<(PathBuf, Value)>>>;

const FILE_NAME: &str = "freeRGB-settings.json";

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Backup>();
    let shown = Shown::default();

    let c = ctx.clone();
    g.on_save(move || {
        pick(&c, Some(FILE_NAME), |ctx, path| {
            let params = json!({
                "path": path,
                "current_name": t("settings.backup.title"),
                "app": app_options(ctx),
            });
            ctx.call("backup.export", params, |ctx, reply| match reply {
                Ok(_) => ctx.toast(&t("settings.backup.saved")),
                Err(error) => fail(ctx, &error),
            });
        });
    });
    let (c, s) = (ctx.clone(), shown.clone());
    g.on_choose(move || {
        let s = s.clone();
        // The state is not `Send`; hand it through the UI thread.
        SHOWN.set(Some(s));
        pick(&c, None, |ctx, path| {
            ctx.call(
                "backup.inspect",
                json!({"path": path}),
                move |ctx, reply| match reply {
                    Ok(value) => {
                        show(ctx, &value["summary"]);
                        if let Some(shown) = SHOWN.with_borrow(Clone::clone) {
                            shown.replace(Some((path, value["digest"].clone())));
                        }
                    }
                    Err(error) => fail(ctx, &error),
                },
            );
        });
    });
    let (c, s) = (ctx.clone(), shown.clone());
    g.on_load(move || {
        let Some((path, digest)) = s.borrow_mut().take() else {
            return;
        };
        c.ui().global::<Backup>().set_open(false);
        let params = json!({"path": path, "digest": digest, "app": app_options(&c)});
        c.call("backup.import", params, |ctx, reply| match reply {
            Ok(value) => finished(ctx, &value, "settings.backup.loaded"),
            Err(error) => fail(ctx, &error),
        });
    });
    let c = ctx.clone();
    g.on_undo(move || {
        c.call("backup.undo", json!({}), |ctx, reply| match reply {
            Ok(value) => finished(ctx, &value, "settings.backup.undone"),
            Err(error) => fail(ctx, &error),
        });
    });
    let c = ctx.clone();
    g.on_close(move || {
        shown.replace(None);
        c.ui().global::<Backup>().set_open(false);
    });

    ctx.on_slice(|ctx, slice, value| {
        if slice == "connection" && value["connected"] == true {
            refresh(ctx);
        }
    });
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn refresh(ctx: &Ctx) {
    ctx.call("backup.status", json!({}), |ctx, reply| {
        if let Ok(value) = reply {
            ctx.ui()
                .global::<Backup>()
                .set_can_undo(value["can_undo"] == true);
        }
    });
}

/// Asks for a file without blocking the window.
fn pick(ctx: &Ctx, save: Option<&'static str>, then: fn(&Ctx, PathBuf)) {
    ctx.ui().global::<Backup>().set_busy(true);
    let title = t(if save.is_some() {
        "settings.backup.save"
    } else {
        "settings.backup.load"
    });
    std::thread::spawn(move || {
        let chosen = dialog::choose(&dialog::Request {
            title: &title,
            filter: "freeRGB",
            save,
            kind: "json",
            start: "",
        });
        on_ui(move |ctx| {
            ctx.ui().global::<Backup>().set_busy(false);
            match chosen {
                Ok(Some(mut path)) => {
                    // Some dialogs do not add the ending themselves.
                    if save.is_some() && path.extension().is_none_or(|e| e != "json") {
                        path.as_mut_os_string().push(".json");
                    }
                    then(ctx, path);
                }
                Ok(None) => {}
                Err(()) => ctx.toast_error(&t("cooling.fancontrol.noDialog")),
            }
        });
    });
}

fn app_options(ctx: &Ctx) -> Value {
    let ui = ctx.ui();
    let g = ui.global::<Settings>();
    let language = usize::try_from(g.get_language() - 1)
        .ok()
        .and_then(|i| crate::i18n::LOCALES.get(i))
        .map(|(tag, _)| *tag);
    json!({
        "language": language,
        "theme": g.get_theme(),
        "automatic_updates": g.get_update_automatic(),
    })
}

/// Takes over the window options through the same path as a click.
fn apply_app_options(ctx: &Ctx, app: &Value) {
    if !app.is_object() {
        return;
    }
    let ui = ctx.ui();
    let g = ui.global::<Settings>();
    let language = app["language"]
        .as_str()
        .and_then(|tag| crate::i18n::LOCALES.iter().position(|(t, _)| *t == tag))
        .map_or(0, |i| i as i32 + 1);
    if language != g.get_language() {
        g.set_language(language);
        g.invoke_set_language(language);
    }
    let theme = app["theme"].as_i64().unwrap_or(0).clamp(0, 2) as i32;
    if theme != g.get_theme() {
        g.set_theme(theme);
        g.invoke_set_theme(theme);
    }
    let automatic = app["automatic_updates"] == true;
    if automatic != g.get_update_automatic() {
        g.set_update_automatic(automatic);
        g.invoke_set_automatic(automatic);
    }
}

fn finished(ctx: &Ctx, value: &Value, message: &str) {
    apply_app_options(ctx, &value["app"]);
    refresh(ctx);
    let mut missing: Vec<&str> = value["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["name"].as_str())
        .collect();
    missing.dedup();
    if missing.is_empty() {
        ctx.toast(&t(message));
    } else {
        let names = missing.join(", ");
        ctx.toast_error(&tf("settings.backup.partial", &[("name", &names)]));
    }
}

fn fail(ctx: &Ctx, error: &freergb_session::queue::CallError) {
    let text = crate::ctx::error_text(error);
    match text.as_str() {
        "backup:newer" => ctx.toast_error(&t("settings.backup.newer")),
        "backup:damaged" | "backup:foreign" | "backup:too_large" | "backup:changed"
        | "backup:unreadable" => ctx.toast_error(&t("settings.backup.damaged")),
        _ => ctx.fail(error),
    }
}

/// `YYYY-MM-DD` of a Unix time (UTC), after Howard Hinnant's `civil_from_days`.
fn date(seconds: u64) -> String {
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// What is in the file, one line per kind that is there.
fn rows(summary: &Value) -> Vec<(i32, &'static str, u64)> {
    let count = |key: &str| summary[key].as_u64().unwrap_or(0);
    let flag = |key: &str| u64::from(summary[key] == true);
    [
        (0, "nav.lighting", flag("lighting")),
        (1, "nav.profiles", count("profiles")),
        (2, "layout.saved", count("layouts")),
        (3, "settings.backup.effects", count("effects")),
        (4, "nav.cooling", count("cooling")),
        (5, "cooling.setupModel.curves", count("curves")),
        (6, "nav.macros", count("macros")),
        (7, "macros.tab.shortcuts", count("shortcuts")),
        (8, "mainboardRgb.headers", count("headers")),
        (9, "settings.backup.network", count("network")),
        (10, "nav.settings", flag("app")),
    ]
    .into_iter()
    .filter(|row| row.2 > 0)
    .collect()
}

fn show(ctx: &Ctx, summary: &Value) {
    let ui = ctx.ui();
    let g = ui.global::<Backup>();
    let lines: Vec<_> = rows(summary)
        .into_iter()
        .map(|(kind, label, n)| BackupRow {
            kind,
            label: t(label).into(),
            // The two on/off entries have no number to show.
            count: if kind == 0 || kind == 10 {
                "".into()
            } else {
                n.to_string().into()
            },
        })
        .collect();
    g.set_rows(ModelRc::new(VecModel::from(lines)));
    g.set_origin(
        format!(
            "{} · freeRGB {} · {}",
            date(summary["created"].as_u64().unwrap_or(0)),
            summary["app_version"].as_str().unwrap_or_default(),
            summary["os"].as_str().unwrap_or_default(),
        )
        .into(),
    );
    g.set_open(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_present_parts_are_listed() {
        let shown = rows(&json!({"lighting": true, "profiles": 2, "macros": 0, "app": false}));
        assert_eq!(shown, vec![(0, "nav.lighting", 1), (1, "nav.profiles", 2)]);
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_798_000_000), "2026-12-23");
        assert_eq!(date(1_709_208_000), "2024-02-29");
    }
}
