//! Lighting profiles.

use crate::ctx::Ctx;
use crate::i18n::tf;
use crate::ui::Profiles;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The profile in use, and the lighting right after it was saved or loaded.
#[derive(Default)]
struct Active {
    name: String,
    /// `None` until the service has told it.
    light: Option<Light>,
}
type Shared = Rc<RefCell<Active>>;

/// What a profile restores, as far as the pages can change it.
#[derive(Debug, Clone, PartialEq)]
struct Light {
    effect: Value,
    /// Own effects and brightness by device id.
    devices: BTreeMap<String, (Value, Value)>,
}

impl Light {
    fn new(effect: &Value, devices: &Value) -> Self {
        let devices = devices.as_array().into_iter().flatten().filter_map(|d| {
            let id = d["info"]["id"].as_str()?.to_owned();
            Some((id, (d["effects"].clone(), d["brightness"].clone())))
        });
        Self {
            effect: effect.clone(),
            devices: devices.collect(),
        }
    }

    /// Devices that were plugged in or out are no change by the user.
    fn differs(&self, other: &Self) -> bool {
        self.effect != other.effect
            || self
                .devices
                .iter()
                .any(|(id, light)| other.devices.get(id).is_some_and(|o| o != light))
    }
}

fn set_active(ctx: &Ctx, state: &Shared, name: &str) {
    *state.borrow_mut() = Active {
        name: name.to_owned(),
        light: None,
    };
    show(ctx, state);
    let state = state.clone();
    ctx.call("effects.get", Value::Null, move |ctx, effect| {
        ctx.call("devices.list", Value::Null, move |ctx, devices| {
            if let (Ok(effect), Ok(devices)) = (effect, devices) {
                state.borrow_mut().light = Some(Light::new(&effect, &devices));
                show(ctx, &state);
            }
        });
    });
}

fn show(ctx: &Ctx, state: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Profiles>();
    let state = state.borrow();
    let now = Light::new(&ctx.slice("effect"), &ctx.slice("devices"));
    g.set_active(state.name.as_str().into());
    g.set_modified(
        state
            .light
            .as_ref()
            .is_some_and(|light| light.differs(&now)),
    );
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Profiles>();
    let state = Shared::default();

    let (c, active) = (ctx.clone(), state.clone());
    g.on_save(move |name| {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let active = active.clone();
        c.call(
            "profiles.save",
            json!({ "name": name }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    ctx.toast(&tf("profileview.saved", &[("name", &name)]));
                    set_active(ctx, &active, &name);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    });
    let (c, active) = (ctx.clone(), state.clone());
    g.on_load(move |name| {
        let active = active.clone();
        c.call(
            "profiles.load",
            json!({ "name": name.as_str() }),
            move |ctx, reply| match reply {
                Ok(_) => {
                    crate::lighting::switch_on(ctx);
                    ctx.toast(&tf("profileview.loaded", &[("name", &name)]));
                    set_active(ctx, &active, &name);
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
            "effect" | "devices" => show(ctx, &state),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_is_modified_by_the_user_and_not_by_the_hardware() {
        let device = |id: &str, brightness: f64| json!({ "info": { "id": id }, "effects": null, "brightness": brightness, "frames": 1 });
        let effect = json!({ "type": "solid" });
        let saved = Light::new(&effect, &json!([device("a", 1.0), device("b", 1.0)]));
        let unplugged = Light::new(&effect, &json!([device("a", 1.0), device("c", 0.1)]));
        assert!(!saved.differs(&unplugged));
        let dimmed = Light::new(&effect, &json!([device("a", 0.5), device("b", 1.0)]));
        assert!(saved.differs(&dimmed));
        let other = Light::new(&json!({ "type": "gradient" }), &json!([]));
        assert!(saved.differs(&other));
    }
}
