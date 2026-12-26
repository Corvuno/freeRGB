//! Quiet mode: one press, one hour. The daemon decides when it has to end;
//! this side only shows its state (docs/COOLING_SAFETY.md, "Quiet mode").

use super::{connected, locked};
use crate::ctx::{error_text, Ctx};
use crate::i18n::{t, tf};
use crate::ui::Quiet;
use serde_json::Value;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// An end nobody noticed is no news any more after an hour.
const NEWS_S: u64 = 3600;

/// Why quiet mode did not start or ended early; empty for expected ends.
fn reason(value: &Value) -> String {
    let degrees = |key: &str| format!("{:.0}", value[key].as_f64().unwrap_or(0.0));
    let sensor = value["sensor"].as_str().unwrap_or_default();
    match value["reason"].as_str() {
        Some("too_warm") => tf(
            "cooling.quiet.tooWarm",
            &[("sensor", sensor), ("value", &degrees("celsius"))],
        ),
        Some("sensor_lost") => tf("cooling.quiet.sensorLost", &[("sensor", sensor)]),
        Some("fans_changed") => t("cooling.quiet.fansChanged"),
        Some("service_refused") => t("cooling.quiet.background"),
        Some("interrupted") => t("cooling.quiet.interrupted"),
        _ => String::new(),
    }
}

/// Without a fan to slow down or a sensor to watch there is no button.
fn offered(view: &Value) -> bool {
    view["active"] == true
        || (view["fans"].as_u64().is_some_and(|n| n > 0)
            && view["refusal"]["reason"] != "no_temperature")
}

fn show(ctx: &Ctx, dismissed: &Value) {
    let ui = ctx.ui();
    let g = ui.global::<Quiet>();
    let view = ctx.slice("cooling_quiet");
    let active = view["active"] == true && connected(ctx);
    g.set_offered(connected(ctx) && !locked(ctx) && offered(&view));
    g.set_active(active);
    let minutes = view["remaining_s"].as_u64().unwrap_or(0).div_ceil(60);
    g.set_remaining(format!("{minutes} min").into());
    let recent = view["ended_ago_s"].as_u64().is_some_and(|s| s < NEWS_S);
    let news = !active && recent && view["ended"] != *dismissed;
    g.set_ended(
        if news {
            reason(&view["ended"])
        } else {
            String::new()
        }
        .into(),
    );
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Quiet>();
    let dismissed = Rc::new(RefCell::new(Value::Null));
    let (c, d) = (ctx.clone(), dismissed.clone());
    g.on_toggle(move || {
        if c.slice("cooling_quiet")["active"] == true {
            c.act("cooling.quiet.stop", Value::Null, "");
            return;
        }
        *d.borrow_mut() = Value::Null;
        c.call("cooling.quiet.start", Value::Null, |ctx, reply| {
            if let Err(error) = reply {
                let why = reason(&ctx.slice("cooling_quiet")["refusal"]);
                ctx.toast_error(&if why.is_empty() {
                    error_text(&error)
                } else {
                    why
                });
            }
        });
    });
    let (c, d) = (ctx.clone(), dismissed.clone());
    g.on_dismiss(move || {
        *d.borrow_mut() = c.slice("cooling_quiet")["ended"].clone();
        show(&c, &d.borrow());
    });
    show(ctx, &dismissed.borrow());
    ctx.on_slice(move |ctx, slice, _| {
        if matches!(slice, "cooling_quiet" | "connection" | "onboarding") {
            show(ctx, &dismissed.borrow());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_button_needs_a_fan_and_a_sensor() {
        assert!(!offered(&Value::Null));
        assert!(!offered(
            &json!({"fans": 0, "refusal": {"reason": "no_fans"}})
        ));
        assert!(!offered(
            &json!({"fans": 1, "refusal": {"reason": "no_temperature"}})
        ));
        assert!(offered(
            &json!({"fans": 1, "refusal": {"reason": "too_warm"}})
        ));
        assert!(offered(&json!({"fans": 0, "active": true})));
    }

    #[test]
    fn only_unexpected_ends_are_explained() {
        for quiet in ["time_over", "stopped"] {
            assert_eq!(reason(&json!({"reason": quiet})), "");
        }
        assert_eq!(reason(&Value::Null), "");
        let warm = json!({"reason": "too_warm", "sensor": "k10temp Tctl", "celsius": 80.6});
        assert!(reason(&warm).contains("k10temp Tctl") && reason(&warm).contains("81"));
        for unexpected in [
            "sensor_lost",
            "fans_changed",
            "interrupted",
            "service_refused",
        ] {
            assert!(!reason(&json!({"reason": unexpected})).is_empty());
        }
    }
}
