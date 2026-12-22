//! First-run wizard (welcome, safety notice, devices, fans, done) as in the
//! egui client, plus the "run again" and "withdraw" actions of Settings.
//! The safety wording is copied word for word from
//! `freergb-gui/src/onboarding.rs`; a test keeps both in step and the version
//! must match the daemon's `SAFETY_TEXT_VERSION`.

use crate::ctx::Ctx;
use crate::ui::{Confirmation, Onboarding, Risk, Shell, WizardDevice};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::Cell;
use std::rc::Rc;

const SAFETY_TEXT_VERSION: u32 = 3;
const SAFETY_TITLE: &str = "Read this before freeRGB controls your fans and pumps";
const SAFETY_RISKS: [(&str, &str); 4] = [
    ("Hardware damage and overheating", "freeRGB can lower fan and pump speeds. Wrong settings, wrong header assignments, untested hardware or software faults can make components overheat and be damaged or destroyed."),
    ("Data loss", "Overheating can cause crashes, sudden shutdowns and corrupted files. Keep backups of important data."),
    ("Fire", "Overheated or failing components, power supplies or batteries can catch fire."),
    ("Serious injury and, in extreme cases, death", "A fire, burns from hot components or electrical faults can seriously injure people and, in extreme cases, be fatal."),
];
const SAFETY_TERMS: [&str; 8] = [
    "freeRGB is free, experimental open-source software provided by a private individual, without warranty. Motherboard fan control is new and has not been confirmed on real hardware for most boards.",
    "Normal settings request at least 40 % fan speed (or a higher backend minimum) and 100 % for pumps. \"Unrestricted\" settings can bypass these limits, including pump protection.",
    "In supported curve modes, a missing, stale or critical temperature requests 100 %. In fixed-speed (Manual) mode on Linux hwmon and GPU, a missing, invalid, stale or critical temperature, or a controller loop gap, requests 100 % - only when the controller runs again. GPU fixed-speed mode currently has no temperature source and therefore requests 100 %.",
    "On Linux hwmon and GPU, release, pause, normal shutdown and write faults attempt to return control to firmware or driver automatic mode. After a crash, recovery is attempted only when freeRGB next starts. Failed returns stay recorded and block reuse of the affected channels.",
    "On Windows motherboards, lower-tier channels attempt a return to firmware on a fault. Verified-tier channels instead request 100 % and stay reserved until the fault is explicitly resolved.",
    "A request is not proof: freeRGB cannot confirm the actual fan speed or cooling. No recovery is promised while freeRGB stays stopped, after an operating system, driver or power failure, or when drivers, firmware or hardware ignore commands. These measures may reduce risk; they cannot exclude it.",
    "You use fan and pump control at your own risk. Watch temperatures after every change and do not leave the system unattended while testing.",
    "freeRGB is provided free of charge by a private individual. To the extent permitted by law, liability is limited to intent and gross negligence and to fraudulently concealed defects. Liability for injury to life, body or health, for intent or gross negligence, and under mandatory product liability law is not limited.",
];
const SAFETY_CONFIRMATIONS: [&str; 2] = [
    "I have read and understood these risks.",
    "I use freeRGB's fan and pump control at my own risk, within the limits described above.",
];

const SAFETY_STEP: i32 = 1;
const DEVICES_STEP: i32 = 2;
const FANS_STEP: i32 = 3;

/// The wizard covers the window while the daemon says setup is unfinished.
/// `finished` bridges the time until the next poll after "Open freeRGB".
fn wanted(finished: bool, onboarding: &Value) -> bool {
    !finished && onboarding["completed"] == false
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    let confirmations: Rc<VecModel<Confirmation>> = Rc::new(VecModel::from(
        SAFETY_CONFIRMATIONS
            .iter()
            .map(|text| Confirmation {
                text: (*text).into(),
                checked: false,
            })
            .collect::<Vec<_>>(),
    ));
    g.set_confirmations(confirmations.clone().into());
    g.set_safety_title(SAFETY_TITLE.into());
    let risks: Vec<_> = SAFETY_RISKS
        .iter()
        .map(|(title, text)| Risk {
            title: (*title).into(),
            text: (*text).into(),
        })
        .collect();
    g.set_risks(ModelRc::new(VecModel::from(risks)));
    let terms: Vec<SharedString> = SAFETY_TERMS.iter().map(|t| (*t).into()).collect();
    g.set_terms(ModelRc::new(VecModel::from(terms)));

    let (c, model) = (ctx.clone(), confirmations.clone());
    g.on_check(move |index, checked| {
        let index = index as usize;
        if let Some(mut row) = model.row_data(index) {
            row.checked = checked;
            model.set_row_data(index, row);
        }
        let all = model.iter().all(|r| r.checked);
        c.ui().global::<Onboarding>().set_all_checked(all);
    });

    let c = ctx.clone();
    g.on_accept(move || {
        c.ui().global::<Onboarding>().set_busy(true);
        c.call(
            "safety.acknowledge",
            json!({ "version": SAFETY_TEXT_VERSION, "accepted": true }),
            |ctx, reply| {
                let ui = ctx.ui();
                let g = ui.global::<Onboarding>();
                g.set_busy(false);
                match reply {
                    Ok(_) => {
                        g.set_confirming(false);
                        g.set_acknowledged(true);
                        if g.get_step() == SAFETY_STEP {
                            g.set_step(DEVICES_STEP);
                        }
                    }
                    Err(error) => ctx.fail(&error),
                }
            },
        );
    });

    let c = ctx.clone();
    g.on_devices_done(move || {
        c.act("modules.setup.complete", Value::Null, "");
        c.ui().global::<Onboarding>().set_step(FANS_STEP);
    });

    let finished: Rc<Cell<bool>> = Rc::default();
    let (c, done) = (ctx.clone(), finished.clone());
    g.on_finish(move || {
        c.ui().global::<Onboarding>().set_busy(true);
        let done = done.clone();
        c.call("onboarding.complete", Value::Null, move |ctx, reply| {
            let ui = ctx.ui();
            let g = ui.global::<Onboarding>();
            g.set_busy(false);
            match reply {
                Ok(_) => {
                    done.set(true);
                    g.set_active(false);
                    ui.global::<Shell>().set_page(0);
                    ctx.set_page(0);
                }
                Err(error) => ctx.fail(&error),
            }
        });
    });

    let (c, done, model) = (ctx.clone(), finished.clone(), confirmations.clone());
    g.on_run_again(move || {
        let (done, model) = (done.clone(), model.clone());
        c.call(
            "onboarding.reset",
            Value::Null,
            move |ctx, reply| match reply {
                Ok(_) => {
                    done.set(false);
                    restart(ctx, &model);
                    ctx.ui().global::<Onboarding>().set_active(true);
                }
                Err(error) => ctx.fail(&error),
            },
        );
    });

    let c = ctx.clone();
    g.on_revoke(move || c.act("safety.revoke", Value::Null, ""));

    ctx.on_slice(move |ctx, slice, value| {
        let ui = ctx.ui();
        let g = ui.global::<Onboarding>();
        match slice {
            "onboarding" => {
                g.set_acknowledged(value["safety_acknowledged"] == true);
                if value["completed"] == true {
                    // Start from the beginning if it is ever opened again.
                    finished.set(false);
                    if g.get_step() != 0 {
                        restart(ctx, &confirmations);
                    }
                }
                g.set_active(wanted(finished.get(), value));
            }
            "devices" => {
                let rows: Vec<_> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|d| WizardDevice {
                        name: d["info"]["name"].as_str().unwrap_or_default().into(),
                        id: d["info"]["id"].as_str().unwrap_or_default().into(),
                        kind: d["info"]["kind"].as_str().unwrap_or_default().into(),
                    })
                    .collect();
                if !g.get_devices().iter().eq(rows.iter().cloned()) {
                    g.set_devices(ModelRc::new(VecModel::from(rows)));
                }
            }
            _ => {}
        }
    });
}

fn restart(ctx: &Ctx, confirmations: &VecModel<Confirmation>) {
    for i in 0..confirmations.row_count() {
        if let Some(mut row) = confirmations.row_data(i) {
            row.checked = false;
            confirmations.set_row_data(i, row);
        }
    }
    let ui = ctx.ui();
    let g = ui.global::<Onboarding>();
    g.set_all_checked(false);
    g.set_confirming(false);
    g.set_step(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_text_matches_the_egui_client_word_for_word() {
        let egui = include_str!("../../freergb-gui/src/onboarding.rs");
        let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\\\""));
        let mut all = vec![SAFETY_TITLE];
        all.extend(SAFETY_RISKS.iter().flat_map(|(a, b)| [*a, *b]));
        all.extend(SAFETY_TERMS);
        all.extend(SAFETY_CONFIRMATIONS);
        for text in all {
            assert!(egui.contains(&quoted(text)), "{text}");
        }
        assert!(egui.contains(&format!(
            "SAFETY_TEXT_VERSION: u32 = {SAFETY_TEXT_VERSION};"
        )));
    }

    #[test]
    fn covers_the_window_only_while_setup_is_unfinished() {
        assert!(wanted(false, &json!({"completed": false})));
        assert!(!wanted(true, &json!({"completed": false})));
        assert!(!wanted(false, &json!({"completed": true})));
        assert!(!wanted(false, &Value::Null));
    }
}
