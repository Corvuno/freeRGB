//! Keyboard reactions at the end of the Devices tab. A thin editor for the
//! daemon-owned settings, ported from the egui client (`keyboard_reactive.rs`);
//! no hooks or LED mapping here.

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::ui::{Keyboard, KeyboardDevice};
use freergb_core::Rgb;
use freergb_effects::keyboard::ReactiveConfig;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Page {
    /// `None` follows what the daemon has saved.
    draft: RefCell<Option<ReactiveConfig>>,
    rows: Rc<VecModel<KeyboardDevice>>,
}

fn saved(state: &Value) -> Option<ReactiveConfig> {
    serde_json::from_value(state["config"].clone()).ok()
}

pub fn init(ctx: &Ctx) {
    let page = Rc::new(Page::default());
    let ui = ctx.ui();
    let g = ui.global::<Keyboard>();
    g.set_devices(page.rows.clone().into());

    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_enabled(move |on| edit(&c, &p, |config| config.enabled = on));
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_color(move |color| {
        edit(&c, &p, |config| {
            config.color = Rgb::new(color.red(), color.green(), color.blue());
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_fade(move |ms| {
        edit(&c, &p, |config| {
            config.fade_ms = ms.round().clamp(50.0, 5000.0) as u32;
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_iso(move |iso| edit(&c, &p, |config| config.iso = iso));
    let (c, p) = (ctx.clone(), page.clone());
    g.on_set_device(move |id, on| {
        edit(&c, &p, |config| {
            if on {
                config.devices.insert(id.to_string());
            } else {
                config.devices.remove(id.as_str());
            }
        })
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_discard(move || {
        p.draft.replace(None);
        show(&c, &p);
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_apply(move || {
        let Some(config) = p
            .draft
            .borrow()
            .clone()
            .or_else(|| saved(&c.slice("keyboard_reactive")))
        else {
            return;
        };
        if let Err(error) = config.validate() {
            c.toast_error(&error);
            return;
        }
        c.act(
            "keyboard.reactive.configure",
            json!({ "config": config }),
            t("settings.kbd.saved"),
        );
    });
    let (c, p) = (ctx.clone(), page.clone());
    g.on_disable(move || {
        p.draft.replace(None);
        show(&c, &p);
        c.act("keyboard.reactive.disable", json!({}), "");
    });
    let c = ctx.clone();
    g.on_preview(move || c.act("keyboard.reactive.preview", json!({ "usage": 4 }), ""));

    ctx.on_slice(move |ctx, slice, _| {
        if slice == "keyboard_reactive" {
            show(ctx, &page);
        }
    });
}

fn edit(ctx: &Ctx, page: &Page, change: impl FnOnce(&mut ReactiveConfig)) {
    let Some(saved) = saved(&ctx.slice("keyboard_reactive")) else {
        return;
    };
    let mut config = page.draft.borrow().clone().unwrap_or(saved);
    change(&mut config);
    page.draft.replace(Some(config));
    show(ctx, page);
}

fn device_row(device: &Value, config: &ReactiveConfig) -> KeyboardDevice {
    let id = device["id"].as_str().unwrap_or_default();
    let mapped = device["keys"].as_object().map_or(0, serde_json::Map::len);
    let connected = device["connected"] != false;
    let selected = config.devices.contains(id);
    let name = device["name"].as_str().unwrap_or_default();
    let mut label = tf(
        "settings.kbd.device",
        &[("name", name), ("n", &mapped.to_string())],
    );
    if !connected {
        label.push_str(&t("settings.kbd.disconnected"));
    }
    KeyboardDevice {
        id: id.into(),
        label: label.into(),
        selected,
        // A selected keyboard can always be removed again.
        selectable: selected || connected && mapped > 0,
    }
}

fn show(ctx: &Ctx, page: &Page) {
    let ui = ctx.ui();
    let g = ui.global::<Keyboard>();
    let state = ctx.slice("keyboard_reactive");
    let Some(saved) = saved(&state) else {
        g.set_available(false);
        return;
    };
    let config = {
        let mut draft = page.draft.borrow_mut();
        if draft.as_ref() == Some(&saved) {
            *draft = None;
        }
        draft.clone().unwrap_or(saved)
    };
    g.set_available(true);
    g.set_dirty(page.draft.borrow().is_some());
    g.set_on(config.enabled);
    let [r, green, b] = config.color.to_array();
    g.set_color(slint::Color::from_rgb_u8(r, green, b));
    g.set_fade(config.fade_ms as f32);
    g.set_iso(config.iso);
    g.set_has_targets(!config.devices.is_empty());
    let mut problem = config.validate().err().unwrap_or_default();
    if problem.is_empty() {
        problem = state["status"]["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
    }
    g.set_problem(problem.into());
    // Only an unusual state is worth a line.
    let state_name = state["status"]["state"].as_str().unwrap_or("unavailable");
    let usual = matches!(state_name, "running" | "starting" | "disabled");
    let status = if usual {
        String::new()
    } else {
        tf("settings.kbd.capture", &[("state", state_name)])
    };
    g.set_status(status.into());
    let rows: Vec<_> = state["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| device_row(d, &config))
        .collect();
    let same = page.rows.row_count() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, r)| page.rows.row_data(i).is_some_and(|o| o.id == r.id));
    if !same {
        page.rows.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if page.rows.row_data(i).as_ref() != Some(&row) {
            page.rows.set_row_data(i, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usable_keyboards_can_be_added() {
        let mut config = ReactiveConfig::default();
        let device = |connected, keys: Value| json!({"id": "k", "name": "K", "connected": connected, "keys": keys});
        assert!(device_row(&device(true, json!({"4": 0})), &config).selectable);
        assert!(!device_row(&device(true, json!({})), &config).selectable);
        assert!(!device_row(&device(false, json!({"4": 0})), &config).selectable);
        config.devices.insert("k".into());
        let row = device_row(&device(false, json!({})), &config);
        assert!(row.selectable && row.selected);
    }
}
