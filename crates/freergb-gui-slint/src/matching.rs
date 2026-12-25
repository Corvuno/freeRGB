//! Matching the colours of different devices: white on all of them, then warmth,
//! tint and brightness of one until it looks like the others.

use crate::ctx::Ctx;
use crate::ui::Match;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// How far a slider at its end dims a channel.
const RANGE: f32 = 0.6;
/// Longer than the dialog's timer, short enough to end soon after the app.
const HOLD_SECONDS: u64 = 5;

struct Device {
    id: String,
    name: String,
    gain: [f32; 3],
    brightness: f32,
}

/// Red, green and blue gain for warmth (positive is cooler) and tint (positive
/// is pink, negative green). Channels are only ever dimmed.
fn gain(warmth: f32, tint: f32) -> [f32; 3] {
    let cut = |amount: f32| 1.0 - RANGE * amount.clamp(0.0, 1.0);
    let sides = cut(-tint);
    [cut(warmth) * sides, cut(tint), cut(-warmth) * sides]
}

/// The slider positions that give `gain`.
fn sliders([r, g, b]: [f32; 3]) -> (f32, f32) {
    let top = r.max(b).max(0.01);
    let amount = |gain: f32| ((1.0 - gain) / RANGE).clamp(0.0, 1.0);
    let warmth = amount(r / top) - amount(b / top);
    let tint = if g < top {
        amount(g / top)
    } else {
        -amount(top / g.max(0.01))
    };
    (warmth, tint)
}

fn devices(value: &Value) -> Vec<Device> {
    let device = |d: &Value| {
        Some(Device {
            id: d["info"]["id"].as_str()?.to_owned(),
            name: d["info"]["name"].as_str()?.to_owned(),
            gain: serde_json::from_value(d["color_balance"].clone()).unwrap_or([1.0; 3]),
            brightness: d["brightness"].as_f64().unwrap_or(1.0) as f32,
        })
    };
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(device)
        .collect()
}

fn show(g: &Match, list: &[Device], index: usize) {
    let Some(device) = list.get(index) else {
        return;
    };
    let (warmth, tint) = sliders(device.gain);
    g.set_picked(index as i32);
    g.set_warmth(warmth);
    g.set_tint(tint);
    g.set_brightness(device.brightness);
}

pub fn init(ctx: &Ctx) {
    // Read once when the dialog opens; while it is up this is the truth.
    let list: Rc<RefCell<Vec<Device>>> = Rc::default();
    let ui = ctx.ui();
    let g = ui.global::<Match>();

    let hold =
        |c: &Ctx, seconds: u64| c.act("devices.show_white", json!({ "seconds": seconds }), "");

    let (c, l) = (ctx.clone(), list.clone());
    g.on_start(move || {
        *l.borrow_mut() = devices(&c.slice("devices"));
        let ui = c.ui();
        let g = ui.global::<Match>();
        let names: Vec<SharedString> = l.borrow().iter().map(|d| d.name.as_str().into()).collect();
        g.set_names(ModelRc::new(VecModel::from(names)));
        show(&g, &l.borrow(), 0);
        g.set_open(true);
        hold(&c, HOLD_SECONDS);
    });
    let c = ctx.clone();
    g.on_hold(move || hold(&c, HOLD_SECONDS));
    let c = ctx.clone();
    g.on_close(move || {
        c.ui().global::<Match>().set_open(false);
        hold(&c, 0);
    });
    let (c, l) = (ctx.clone(), list.clone());
    g.on_pick(move |index| show(&c.ui().global::<Match>(), &l.borrow(), index as usize));

    let set_gain = |c: &Ctx, device: &mut Device, gain: [f32; 3]| {
        device.gain = gain;
        let params = json!({ "id": device.id, "gain": gain });
        c.act("devices.set_color_balance", params, "");
    };
    let (c, l) = (ctx.clone(), list.clone());
    g.on_adjust(move || {
        let ui = c.ui();
        let g = ui.global::<Match>();
        if let Some(device) = l.borrow_mut().get_mut(g.get_picked() as usize) {
            set_gain(&c, device, gain(g.get_warmth(), g.get_tint()));
        }
    });
    let (c, l) = (ctx.clone(), list.clone());
    g.on_reset(move || {
        let ui = c.ui();
        let g = ui.global::<Match>();
        let index = g.get_picked() as usize;
        if let Some(device) = l.borrow_mut().get_mut(index) {
            set_gain(&c, device, [1.0; 3]);
        }
        show(&g, &l.borrow(), index);
    });
    let (c, l) = (ctx.clone(), list.clone());
    g.on_dim(move || {
        let ui = c.ui();
        let g = ui.global::<Match>();
        if let Some(device) = l.borrow_mut().get_mut(g.get_picked() as usize) {
            device.brightness = g.get_brightness();
            let params = json!({ "id": device.id, "value": device.brightness });
            c.act("devices.set_brightness", params, "");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_round_trip_and_never_brighten() {
        assert_eq!(gain(0.0, 0.0), [1.0; 3]);
        for warmth in [-1.0, -0.4, 0.0, 0.7, 1.0] {
            for tint in [-1.0, -0.3, 0.0, 0.5, 1.0] {
                let g = gain(warmth, tint);
                assert!(g.iter().all(|v| (0.0..=1.0).contains(v)), "{g:?}");
                let (w, t) = sliders(g);
                assert!((w - warmth).abs() < 0.001, "{warmth} {tint} -> {w}");
                assert!((t - tint).abs() < 0.001, "{warmth} {tint} -> {t}");
            }
        }
    }
}
