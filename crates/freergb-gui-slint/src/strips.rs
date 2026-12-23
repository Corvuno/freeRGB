//! LED strips and lights on the network that the user enters by address. The service keeps
//! the list and drives them (docs/NETWORK_LEDS.md); this side edits one entry
//! at a time and sends the whole list back.

use crate::ctx::{error_text, Ctx};
use crate::i18n::t;
use crate::ui::{AbsentRow, Strips};
use freergb_net::{Protocol, Target, TargetError, MAX_LEDS};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// In the order of the type list in the dialog.
const KINDS: [(Protocol, &str); 5] = [
    (Protocol::Wled, "WLED"),
    (Protocol::Lifx, "LIFX"),
    (Protocol::Yeelight, "Yeelight"),
    (Protocol::Ddp, "DDP"),
    (Protocol::E131, "E1.31"),
];

#[derive(Default)]
struct State {
    list: Vec<Target>,
    /// Ids of the devices the service drives now.
    devices: Vec<String>,
    /// The entry being changed, as it was when the dialog opened.
    editing: Option<Target>,
    busy: bool,
}

/// The fields of the dialog as the user typed them.
#[derive(Clone, Default)]
struct Form {
    kind: usize,
    name: String,
    address: String,
    leds: String,
    universe: String,
    white: bool,
}

#[derive(Debug, PartialEq)]
enum Problem {
    /// Not filled in yet; nothing to complain about.
    Missing,
    Address,
    Leds,
    Universe,
    Taken,
}

impl Problem {
    fn text(&self) -> String {
        match self {
            Problem::Missing => String::new(),
            Problem::Address => t("network.error.address"),
            Problem::Leds => format!("{}: 1–{MAX_LEDS}", t("devices.leds")),
            Problem::Universe => format!("{}: 1–63999", t("network.universe")),
            Problem::Taken => t("network.error.taken"),
        }
    }
}

/// `WLED`, or with a number if another strip already has that name.
fn free_name(kind: usize, others: &[&Target]) -> String {
    let base = KINDS[kind].1;
    std::iter::once(base.to_owned())
        .chain((2..).map(|i| format!("{base} {i}")))
        .find(|name| others.iter().all(|o| o.name != *name))
        .expect("a free name")
}

/// Could still become an IP address by typing on.
fn unfinished(address: &str) -> bool {
    let number = |part: &str| part.parse::<u8>().is_ok();
    let (rest, last) = address.rsplit_once('.').unwrap_or(("", address));
    let dots = address.matches('.').count();
    let v4 = dots <= 3
        && (dots == 0 || rest.split('.').all(number))
        && (last.is_empty() || dots < 3 && number(last));
    let v6 = |c: char| c == ':' || c.is_ascii_hexdigit();
    v4 || address.contains(':') && address.chars().all(v6)
}

impl Form {
    fn target(&self, others: &[&Target]) -> Result<Target, Problem> {
        let protocol = KINDS[self.kind].0;
        // The others need no more than an address.
        let sized = matches!(protocol, Protocol::Ddp | Protocol::E131);
        let (address, leds, universe) =
            (self.address.trim(), self.leds.trim(), self.universe.trim());
        if address.is_empty() || sized && leds.is_empty() {
            return Err(Problem::Missing);
        }
        let name = match self.name.trim() {
            "" => free_name(self.kind, others),
            name => name.chars().take(64).collect(),
        };
        let target = Target {
            name,
            address: address.parse().map_err(|_| {
                if unfinished(address) {
                    Problem::Missing
                } else {
                    Problem::Address
                }
            })?,
            protocol,
            leds: if sized {
                Some(leds.parse().map_err(|_| Problem::Leds)?)
            } else {
                None
            },
            universe: match protocol {
                Protocol::E131 if !universe.is_empty() => {
                    Some(universe.parse().map_err(|_| Problem::Universe)?)
                }
                _ => None,
            },
            rgbw: self.white && sized,
        };
        target.check().map_err(|e| match e {
            TargetError::Leds => Problem::Leds,
            TargetError::Universe => Problem::Universe,
            _ => Problem::Address,
        })?;
        if others.iter().any(|other| other.overlaps(&target)) {
            return Err(Problem::Taken);
        }
        Ok(target)
    }

    fn of(target: &Target) -> Self {
        let number = |n: Option<usize>| n.map_or_else(String::new, |n| n.to_string());
        Form {
            kind: KINDS
                .iter()
                .position(|k| k.0 == target.protocol)
                .unwrap_or_default(),
            name: target.name.clone(),
            address: target.address.to_string(),
            leds: number(target.leds),
            universe: number(target.universe.map(usize::from)),
            white: target.rgbw,
        }
    }

    fn read(g: &Strips) -> Self {
        Form {
            kind: (g.get_kind().max(0) as usize).min(KINDS.len() - 1),
            name: g.get_name().into(),
            address: g.get_address().into(),
            leds: g.get_leds().into(),
            universe: g.get_universe().into(),
            white: g.get_white(),
        }
    }

    fn write(self, g: &Strips) {
        g.set_kind(self.kind as i32);
        g.set_name(self.name.into());
        g.set_address(self.address.into());
        g.set_leds(self.leds.into());
        g.set_universe(self.universe.into());
        g.set_white(self.white);
    }
}

impl State {
    fn others(&self) -> Vec<&Target> {
        let editing = self.editing.as_ref();
        self.list.iter().filter(|t| Some(*t) != editing).collect()
    }

    /// The list with the edited entry replaced, or removed for `None`.
    fn with(&self, entry: Option<Target>) -> Vec<Target> {
        let mut list = self.list.clone();
        let at = list.iter().position(|t| Some(t) == self.editing.as_ref());
        match (at, entry) {
            (Some(i), Some(entry)) => list[i] = entry,
            (Some(i), None) => drop(list.remove(i)),
            (None, Some(entry)) => list.push(entry),
            (None, None) => {}
        }
        list
    }

    fn absent(&self) -> Vec<AbsentRow> {
        let missing = |t: &&Target| !self.devices.contains(&t.id().0);
        let row = |t: &Target| AbsentRow {
            id: t.id().0.into(),
            name: t.name.as_str().into(),
            detail: t.address.to_string().into(),
        };
        self.list.iter().filter(missing).map(row).collect()
    }
}

fn check(ctx: &Ctx, state: &State) {
    let ui = ctx.ui();
    let g = ui.global::<Strips>();
    let result = Form::read(&g).target(&state.others());
    g.set_can_save(result.is_ok() && !state.busy);
    g.set_error(result.err().map_or_else(String::new, |p| p.text()).into());
}

fn open(ctx: &Ctx, state: &mut State, editing: Option<Target>) {
    let ui = ctx.ui();
    let g = ui.global::<Strips>();
    let name = editing.as_ref().map_or("", |t| t.name.as_str());
    g.set_editing(name.into());
    editing.as_ref().map(Form::of).unwrap_or_default().write(&g);
    state.editing = editing;
    state.busy = false;
    check(ctx, state);
    g.set_open(true);
}

fn send(ctx: &Ctx, state: &Rc<RefCell<State>>, list: &[Target]) {
    state.borrow_mut().busy = true;
    ctx.ui().global::<Strips>().set_can_save(false);
    let state = state.clone();
    ctx.call(
        "network.set",
        json!({ "devices": list }),
        move |ctx, reply| {
            state.borrow_mut().busy = false;
            let ui = ctx.ui();
            let g = ui.global::<Strips>();
            match reply {
                Ok(view) => {
                    g.set_open(false);
                    show(ctx, &mut state.borrow_mut(), &view);
                }
                Err(error) => {
                    check(ctx, &state.borrow());
                    g.set_error(error_text(&error).into());
                }
            }
        },
    );
}

fn show(ctx: &Ctx, state: &mut State, view: &Value) {
    let list = serde_json::from_value(view["devices"].clone());
    let ui = ctx.ui();
    let g = ui.global::<Strips>();
    // An unreadable list must not be replaced by an empty one.
    g.set_available(list.is_ok());
    state.list = list.unwrap_or_default();
    g.set_absent(ModelRc::new(VecModel::from(state.absent())));
}

pub fn init(ctx: &Ctx) {
    let state: Rc<RefCell<State>> = Rc::default();
    let ui = ctx.ui();
    let g = ui.global::<Strips>();

    let (c, s) = (ctx.clone(), state.clone());
    g.on_add(move || open(&c, &mut s.borrow_mut(), None));
    let (c, s) = (ctx.clone(), state.clone());
    g.on_edit(move |id| {
        let mut state = s.borrow_mut();
        let found = state.list.iter().find(|t| t.id().0 == id.as_str()).cloned();
        if found.is_some() {
            open(&c, &mut state, found);
        }
    });
    let (c, s) = (ctx.clone(), state.clone());
    g.on_changed(move || check(&c, &s.borrow()));
    let (c, s) = (ctx.clone(), state.clone());
    g.on_save(move || {
        let list = {
            let state = s.borrow();
            let form = Form::read(&c.ui().global::<Strips>());
            match form.target(&state.others()) {
                Ok(target) if !state.busy => state.with(Some(target)),
                _ => return,
            }
        };
        send(&c, &s, &list);
    });
    let (c, s) = (ctx.clone(), state.clone());
    g.on_remove(move || {
        let list = s.borrow().with(None);
        send(&c, &s, &list);
    });

    ctx.on_slice(move |ctx, slice, value| match slice {
        "network" => show(ctx, &mut state.borrow_mut(), value),
        "devices" => {
            let mut state = state.borrow_mut();
            let all = value.as_array().into_iter().flatten();
            state.devices = all
                .filter_map(|d| d["info"]["id"].as_str())
                .filter(|id| id.starts_with("net:"))
                .map(str::to_owned)
                .collect();
            let absent = ModelRc::new(VecModel::from(state.absent()));
            ctx.ui().global::<Strips>().set_absent(absent);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(kind: usize, address: &str, leds: &str) -> Form {
        Form {
            kind,
            address: address.into(),
            leds: leds.into(),
            ..Form::default()
        }
    }

    #[test]
    fn wled_lifx_and_yeelight_need_only_an_address() {
        // Values left over from another type are not sent.
        let typed = Form {
            white: true,
            universe: "7".into(),
            ..form(0, " 192.168.1.50 ", "30")
        };
        let target = typed.target(&[]).unwrap();
        assert_eq!(
            serde_json::to_value(&target).unwrap(),
            json!({"name": "WLED", "address": "192.168.1.50", "protocol": "wled"})
        );
        let next = form(0, "192.168.1.51", "").target(&[&target]).unwrap();
        assert_eq!(next.name, "WLED 2");
        let lifx = form(1, "192.168.1.60", "30").target(&[]).unwrap();
        assert_eq!((lifx.name.as_str(), lifx.leds), ("LIFX", None));
        let yeelight = form(2, "192.168.1.61", "30").target(&[]).unwrap();
        assert_eq!((yeelight.name.as_str(), yeelight.leds), ("Yeelight", None));
    }

    #[test]
    fn mistakes_are_named_and_empty_fields_are_not() {
        let problem = |f: Form| f.target(&[]).unwrap_err();
        assert_eq!(problem(form(0, "", "")), Problem::Missing);
        assert_eq!(problem(form(3, "10.0.0.2", "")), Problem::Missing);
        assert_eq!(problem(form(0, "192.168.", "")), Problem::Missing);
        assert_eq!(problem(form(0, "fd00:", "")), Problem::Missing);
        assert_eq!(problem(form(0, "192.168.1.500", "")), Problem::Address);
        assert_eq!(problem(form(0, "wled.local", "")), Problem::Address);
        assert_eq!(problem(form(0, "8.8.8.8", "")), Problem::Address);
        assert_eq!(problem(form(3, "10.0.0.2", "5000")), Problem::Leds);
        let universe = Form {
            universe: "0".into(),
            ..form(4, "10.0.0.2", "10")
        };
        assert_eq!(problem(universe), Problem::Universe);
    }

    #[test]
    fn changing_a_strip_keeps_the_others() {
        let a = form(0, "10.0.0.1", "").target(&[]).unwrap();
        let b = form(3, "10.0.0.2", "20").target(&[]).unwrap();
        let state = State {
            list: vec![a.clone(), b.clone()],
            devices: vec![a.id().0],
            editing: Some(b.clone()),
            busy: false,
        };
        let same = Form::of(&b).target(&state.others());
        assert_eq!(same, Ok(b));
        let clash = form(3, "10.0.0.1", "20").target(&state.others());
        assert_eq!(clash, Err(Problem::Taken));
        let moved = form(3, "10.0.0.3", "20").target(&state.others()).unwrap();
        assert_eq!(state.with(Some(moved.clone())), [a.clone(), moved]);
        assert_eq!(state.with(None), [a]);
        // The second one is not driven, so it gets its own row.
        assert_eq!(state.absent().len(), 1);
        assert_eq!(state.absent()[0].detail, "10.0.0.2");
    }
}
