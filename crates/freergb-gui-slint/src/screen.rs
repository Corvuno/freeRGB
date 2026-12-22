//! Which monitor the screen effect mirrors; shown only while it is selected.

use crate::ctx::Ctx;
use crate::i18n::t;
use crate::ui::Screen;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct State {
    /// The last answer of `screen.get`; keeps the fields this page does not show.
    settings: Value,
    monitors: Vec<Value>,
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Screen>();
    let state: Rc<RefCell<State>> = Rc::default();
    let (c, s) = (ctx.clone(), state.clone());
    g.on_load(move || {
        let at = s.clone();
        c.call("screen.get", Value::Null, move |ctx, reply| {
            // Services before this setting existed simply show nothing.
            at.borrow_mut().settings = reply.unwrap_or_default();
            show(ctx, &at.borrow());
        });
        let at = s.clone();
        c.call("screen.monitors", Value::Null, move |ctx, reply| {
            at.borrow_mut().monitors = match reply {
                Ok(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            show(ctx, &at.borrow());
        });
    });
    let (c, s) = (ctx.clone(), state.clone());
    g.on_pick(move |index| {
        let id = usize::try_from(index - 1)
            .ok()
            .and_then(|i| s.borrow().monitors.get(i).map(|m| m["id"].clone()));
        change(&c, &s, "monitor", id.unwrap_or_default());
    });
    let c = ctx.clone();
    g.on_ignore_bars(move |on| change(&c, &state, "ignore_black_bars", json!(on)));
}

fn change(ctx: &Ctx, state: &RefCell<State>, key: &str, value: Value) {
    let mut s = state.borrow_mut();
    if s.settings.is_object() {
        s.settings[key] = value;
        ctx.act("screen.set", s.settings.clone(), "");
    }
}

/// Position in the list; 0 follows the primary monitor.
fn picked(state: &State) -> i32 {
    state
        .monitors
        .iter()
        .position(|m| m["id"].is_string() && m["id"] == state.settings["monitor"])
        .map_or(0, |i| i as i32 + 1)
}

fn show(ctx: &Ctx, state: &State) {
    let ui = ctx.ui();
    let g = ui.global::<Screen>();
    let mut names: Vec<SharedString> = vec![t("screen.primary").into()];
    names.extend(state.monitors.iter().map(|m| {
        let size = format!("{} × {}", m["width"], m["height"]);
        match m["label"].as_str() {
            Some(label) if !label.is_empty() => format!("{label} ({size})").into(),
            _ => size.into(),
        }
    }));
    g.set_monitors(ModelRc::new(VecModel::from(names)));
    g.set_picked(picked(state));
    g.set_bars(state.settings["ignore_black_bars"] == true);
    g.set_ready(state.settings.is_object());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unplugged_monitor_shows_the_primary_one() {
        let mut state = State {
            settings: json!({"monitor": "b"}),
            monitors: vec![json!({"id": "a"}), json!({"id": "b"})],
        };
        assert_eq!(picked(&state), 2);
        state.monitors.pop();
        assert_eq!(picked(&state), 0);
        state.settings["monitor"] = Value::Null;
        assert_eq!(picked(&state), 0);
    }
}
