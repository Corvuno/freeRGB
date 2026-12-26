//! Cooling page: the named fans and their choice (`simple`, `named`), the curve
//! editor (`curve`), and on the expert page every header with all its settings
//! (`fans`) and the rarely used ones (`expert`). Nothing here changes a fan without an
//! explicit click, and never before the safety notice is accepted.

mod board;
mod curve;
mod expert;
mod fans;
mod import;
mod named;
mod quiet;
mod safety;
mod simple;

pub use named::sensor_names;

use crate::ctx::Ctx;
use crate::i18n::t;
use crate::models::strings;
use crate::sensors::{self, Sensor};
use crate::ui::{Cooling, SafetyText};
use freergb_control::FanCurve;
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

type Shared = Rc<RefCell<State>>;

/// A question whose "yes" runs the action.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    /// Load this curve (or a new one) although there are unsaved edits.
    Open(Option<String>),
    DeleteCurve(String),
    Header(String),
    Start(String),
    Background,
    Activate(String),
    DeleteProfile(String),
    Unrestricted,
    Withdraw,
    /// Hand the changed curve to the headers that ran the old one.
    Follow(Vec<String>, FanCurve),
}

struct State {
    // Curve editor
    curve: FanCurve,
    /// The curve as it is saved (or the untouched default).
    base: FanCurve,
    name: Option<String>,
    new_name: String,
    /// Name just stored, until the daemon's list contains it.
    saving: Option<String>,
    /// A saved curve was offered once; from then on the user chooses.
    opened: bool,
    selected: Option<usize>,
    drag: Option<curve::Drag>,
    focus_tick: i32,
    revision: i32,
    /// Key of the live sensor for the marker, empty without sensors.
    source: String,
    sensors: Vec<Sensor>,
    /// The fan whose curve is being edited, if it was opened from the list.
    fan: Option<named::Fan>,
    simple: simple::Simple,
    // Live control
    headers: BTreeMap<String, fans::Draft>,
    applied: BTreeMap<String, fans::Draft>,
    pick: fans::Selection,
    setup: board::Setup,
    duty: f32,
    profile: String,
    profile_name: String,
    // Expert settings
    confirmation: String,
    understood: bool,
    editors: expert::Editors,
    ask: Option<Ask>,
    notice_checked: [bool; safety::CONFIRMATIONS.len()],
}

impl Default for State {
    fn default() -> Self {
        Self {
            curve: curve::new_curve(),
            base: curve::new_curve(),
            name: None,
            new_name: String::new(),
            saving: None,
            opened: false,
            selected: None,
            drag: None,
            focus_tick: 0,
            revision: 0,
            source: String::new(),
            sensors: Vec::new(),
            fan: None,
            simple: simple::Simple::default(),
            headers: BTreeMap::new(),
            applied: BTreeMap::new(),
            pick: fans::Selection::default(),
            setup: board::Setup::default(),
            duty: 60.0,
            profile: String::new(),
            profile_name: String::new(),
            confirmation: String::new(),
            understood: false,
            editors: expert::Editors::default(),
            ask: None,
            notice_checked: Default::default(),
        }
    }
}

/// Whether a motherboard fan turns that has no name yet.
pub fn unnamed_fan(channels: &Value, bindings: &Value, hwmon: &Value) -> bool {
    let bindings = serde_json::from_value(bindings["config"].clone()).unwrap_or_default();
    let facts = named::Facts {
        channels,
        bindings: &bindings,
        hwmon,
        background: &Value::Null,
        sessions: &Value::Null,
        support: &Value::Null,
    };
    let fans = named::fans(&facts);
    fans.iter().any(|fan| fan.spinning() && fan.name.is_none())
}

fn connected(ctx: &Ctx) -> bool {
    ctx.slice("connection")["connected"] == true
}

/// Fan control stays locked unless the daemon confirms the acceptance.
fn locked(ctx: &Ctx) -> bool {
    ctx.slice("onboarding")["safety_acknowledged"] != true
}

fn ask(ctx: &Ctx, state: &mut State, what: Ask, title: String, text: String, yes: String) {
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    g.set_ask_danger(matches!(
        what,
        Ask::Open(_)
            | Ask::DeleteCurve(_)
            | Ask::DeleteProfile(_)
            | Ask::Unrestricted
            | Ask::Withdraw
    ));
    state.ask = Some(what);
    g.set_ask_title(title.into());
    g.set_ask_text(text.into());
    g.set_ask_yes(yes.into());
    g.set_asking(true);
}

fn answer(ctx: &Ctx, shared: &Shared, yes: bool) {
    let mut s = shared.borrow_mut();
    ctx.ui().global::<Cooling>().set_asking(false);
    let Some(what) = s.ask.take().filter(|_| yes) else {
        return;
    };
    match what {
        Ask::Open(name) => {
            curve::open(ctx, &mut s, name);
            curve::show(ctx, &mut s);
        }
        Ask::DeleteCurve(name) => {
            ctx.act(
                "cooling.curves.delete",
                json!({ "name": name }),
                t("cooling.curvesSection.curveDeleted"),
            );
            curve::open(ctx, &mut s, None);
            curve::show(ctx, &mut s);
        }
        Ask::Header(id) => fans::apply_header(ctx, &mut s, shared, id, true),
        Ask::Start(mode) => fans::start(ctx, &s, &mode),
        Ask::Background => fans::run_background(ctx, &s),
        Ask::Activate(name) if !name.is_empty() && !locked(ctx) => {
            ctx.act("cooling.profiles.activate", json!({ "name": name }), "");
        }
        Ask::DeleteProfile(name) if !name.is_empty() => {
            ctx.act("cooling.profiles.delete", json!({ "name": name }), "");
        }
        Ask::Activate(_) | Ask::DeleteProfile(_) => {}
        Ask::Unrestricted if !locked(ctx) => ctx.act(
            "cooling.support.settings",
            json!({ "unrestricted_enabled": true }),
            "",
        ),
        Ask::Unrestricted => {}
        Ask::Follow(ids, curve) => fans::follow(ctx, &ids, &curve),
        Ask::Withdraw => ctx.act("safety.revoke", Value::Null, ""),
    }
}

fn refresh(ctx: &Ctx, state: &mut State) {
    state.sensors = sensors::collect(&ctx.slice("devices"), &ctx.slice("monitoring_sensors"));
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    g.set_locked(locked(ctx));
    curve::show(ctx, state);
    board::show(ctx, state);
    simple::show(ctx, state);
    fans::show(ctx, state);
    expert::show(ctx, state);
}

fn init_notice(ctx: &Ctx, shared: &Shared) {
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    g.set_notice_title(safety::TITLE.into());
    g.set_notice_risks(ModelRc::new(VecModel::from(
        safety::RISKS
            .iter()
            .map(|(title, text)| SafetyText {
                title: (*title).into(),
                text: (*text).into(),
            })
            .collect::<Vec<_>>(),
    )));
    g.set_notice_terms(strings(safety::TERMS.map(str::to_owned).to_vec()));
    g.set_notice_confirmations(strings(safety::CONFIRMATIONS.map(str::to_owned).to_vec()));
    let show_checks = |ctx: &Ctx, s: &State| {
        let ui = ctx.ui();
        let g = ui.global::<Cooling>();
        g.set_notice_checked(ModelRc::new(VecModel::from(s.notice_checked.to_vec())));
        g.set_notice_ready(s.notice_checked.iter().all(|c| *c));
    };
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_notice_show(move |open| {
        // Every reading starts with empty boxes.
        let mut s = s.borrow_mut();
        s.notice_checked = Default::default();
        if !open {
            simple::forget(&mut s);
        }
        show_checks(&c, &s);
        let ui = c.ui();
        let g = ui.global::<Cooling>();
        g.set_notice_sure(false);
        g.set_notice_open(open);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_notice_check(move |i, on| {
        let mut s = s.borrow_mut();
        if let Some(check) = s.notice_checked.get_mut(i as usize) {
            *check = on;
        }
        show_checks(&c, &s);
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_notice_accept(move || {
        let all = s.borrow().notice_checked.iter().all(|c| *c);
        c.ui().global::<Cooling>().set_notice_sure(all);
    });
    let c = ctx.clone();
    g.on_notice_back(move || c.ui().global::<Cooling>().set_notice_sure(false));
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_notice_confirm(move || {
        let ui = c.ui();
        let g = ui.global::<Cooling>();
        g.set_notice_open(false);
        g.set_notice_sure(false);
        if s.borrow().notice_checked.iter().all(|c| *c) {
            c.act(
                "safety.acknowledge",
                json!({ "version": safety::VERSION, "accepted": true }),
                t("onboarding.accepted.title"),
            );
        }
    });
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_notice_withdraw(move || {
        ask(
            &c,
            &mut s.borrow_mut(),
            Ask::Withdraw,
            t("settings.setup.withdraw"),
            t("settings.setup.accepted"),
            t("settings.setup.withdraw"),
        );
    });
}

pub fn init(ctx: &Ctx) {
    let shared: Shared = Rc::default();
    let ui = ctx.ui();
    let g = ui.global::<Cooling>();
    curve::init(ctx, &shared);
    board::init(ctx, &shared);
    simple::init(ctx, &shared);
    fans::init(ctx, &shared);
    expert::init(ctx, &shared);
    import::init(ctx, &shared);
    init_notice(ctx, &shared);
    quiet::init(ctx);
    let (c, s) = (ctx.clone(), shared.clone());
    g.on_answer(move |yes| answer(&c, &s, yes));
    refresh(ctx, &mut shared.borrow_mut());

    ctx.on_slice(move |ctx, slice, value| {
        if !WATCHED.contains(&slice) {
            return;
        }
        let mut s = shared.borrow_mut();
        match slice {
            "curves" => {
                let known = |name: &String| value.get(name).is_some();
                if let Some(name) = s.saving.take().filter(known) {
                    s.name = Some(name);
                    s.new_name.clear();
                }
                // Start with a saved curve instead of an unnamed one.
                let first = value.as_object().and_then(|c| c.keys().next().cloned());
                if let (false, None, Some(name)) = (s.opened, &s.fan, first) {
                    s.opened = true;
                    if s.name.is_none() && s.curve == s.base {
                        curve::open(ctx, &mut s, Some(name));
                    }
                }
            }
            "hwmon" => fans::settle(&mut s),
            _ => {}
        }
        simple::follow(ctx, &mut s, &shared, slice, value);
        refresh(ctx, &mut s);
    });
}

const WATCHED: &[&str] = &[
    "connection",
    "onboarding",
    "devices",
    "monitoring_sensors",
    "curves",
    "hwmon",
    "providers",
    "cooling_channels",
    "cooling_session",
    "cooling_bindings",
    "cooling_background",
    "cooling_support",
    "cooling_profiles",
    "sensor_values",
    "sensor_graph",
    "sensor_sources",
    "curve_set",
    "curve_set_values",
];
