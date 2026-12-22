//! Lighting profiles.

use crate::ctx::Ctx;
use crate::i18n::tf;
use crate::ui::Profiles;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Profiles>();
    // Effect right after loading; the profile counts as active until it changes.
    let loaded: Rc<RefCell<Option<Value>>> = Rc::default();

    let c = ctx.clone();
    g.on_save(move |name| {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let done = tf("profileview.saved", &[("name", &name)]);
        c.act("profiles.save", json!({ "name": name }), done);
    });
    let (c, state) = (ctx.clone(), loaded.clone());
    g.on_load(move |name| {
        let state = state.clone();
        c.call(
            "profiles.load",
            json!({ "name": name.as_str() }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    *state.borrow_mut() = None;
                    ctx.ui().global::<Profiles>().set_active(name.clone());
                    ctx.toast(&tf("profileview.loaded", &[("name", &name)]));
                    ctx.call("effects.get", Value::Null, move |_, reply| {
                        *state.borrow_mut() = reply.ok();
                    });
                }
                Err(error) => ctx.fail(&error),
            },
        );
    });
    let c = ctx.clone();
    g.on_delete(move |name| {
        let done = tf("profileview.deleted", &[("name", &name)]);
        c.act("profiles.delete", json!({ "name": name.as_str() }), done);
    });

    ctx.on_slice(move |ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Profiles>();
        match slice {
            "profiles" => {
                let names: Vec<SharedString> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| Some(n.as_str()?.into()))
                    .collect();
                g.set_available(!value.is_null());
                g.set_names(ModelRc::new(VecModel::from(names)));
            }
            "effect" if loaded.borrow().as_ref().is_some_and(|l| l != value) => {
                *loaded.borrow_mut() = None;
                g.set_active("".into());
            }
            _ => {}
        }
    });
}
