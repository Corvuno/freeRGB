//! Devices page: status and brightness per device, setup of new hardware and
//! the placement of devices on the effect canvas.

use crate::ctx::Ctx;
use crate::i18n::{t, tf};
use crate::layout_file;
use crate::lighting::{own_lights, part_sources, sources, OWN, STAGE_ASPECT};
use crate::matching;
use crate::scene;
use crate::ui::{AppWindow, DeviceRow, Devices, Dot, SensorRow, SetupRow, Tone, Turn};
use freergb_core::{
    Balance, Block, Canvas, LedLayout, Mark, Orientation, Region, Rgb, CANVAS_ASPECT,
};
use freergb_session::queue::CallError;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const EDIT_GRACE: Duration = Duration::from_millis(1500);
const MIN_SIZE: f32 = 0.05;

pub fn init(ctx: &Ctx) {
    let rows: Rc<VecModel<DeviceRow>> = Rc::default();
    // What the layout shows: the parts of a motherboard one by one.
    let places: Rc<VecModel<DeviceRow>> = Rc::default();
    let edited: Rc<Cell<Option<Instant>>> = Rc::default();
    let shapes: Rc<RefCell<Shapes>> = Rc::default();
    let ui = ctx.ui();
    let g = ui.global::<Devices>();
    g.set_rows(rows.clone().into());
    g.set_places(places.clone().into());
    order_calls(ctx, &places, &edited);

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_set_brightness(move |id, value| {
        at.set(Some(Instant::now()));
        // Update the row too, so later refreshes start from the new value.
        if let Some(i) =
            (0..model.row_count()).find(|i| model.row_data(*i).is_some_and(|r| r.id == id))
        {
            if let Some(mut row) = model.row_data(i) {
                row.brightness = value;
                model.set_row_data(i, row);
            }
        }
        c.act(
            "devices.set_brightness",
            json!({ "id": id.as_str(), "value": value }),
            "",
        );
    });

    let (c, model, at) = (ctx.clone(), rows.clone(), edited.clone());
    g.on_set_depth(move |id, value| {
        at.set(Some(Instant::now()));
        // Update the row too, so later refreshes start from the new value.
        if let Some(i) =
            (0..model.row_count()).find(|i| model.row_data(*i).is_some_and(|r| r.id == id))
        {
            if let Some(mut row) = model.row_data(i) {
                row.depth = value;
                model.set_row_data(i, row);
            }
        }
        c.act(
            "devices.set_gamma",
            json!({ "id": id.as_str(), "value": value }),
            "",
        );
    });

    let c = ctx.clone();
    g.on_match_colors(move |id, name| matching::start_device(&c, &id, &name));
    let c = ctx.clone();
    g.on_reset_colors(move |id| matching::set_device(&c, &id, Balance::default()));

    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    let known = shapes.clone();
    g.on_set_region(move |index, x, y, w, h, commit| {
        let Some(mut row) = model.row_data(index as usize) else {
            return;
        };
        if row.whole && !changed(&row, x, y, w, h) {
            // Only clicked: the effect keeps running over all of it.
            return;
        }
        at.set(Some(Instant::now()));
        if w >= 1.0 && h >= 1.0 && !row.part {
            // Gets the whole effect again, drawn where it is.
            row.whole = true;
            let mut upright = row.clone();
            turn_to(&mut upright, 0);
            remember(&c);
            let spot = region(&upright);
            known.borrow_mut().spots.insert(row.id.to_string(), spot);
            put(&c, &row.id, Region::FULL);
            show_turn(&model, index as usize, row);
            return;
        }
        let members = group(&model);
        if row.marked && members.len() > 1 && (row.w, row.h) == (w, h) {
            let places: Vec<_> = members.iter().map(|(_, r)| outer(r)).collect();
            let (dx, dy) = shift(&places, x - row.x, y - row.y);
            if commit {
                remember(&c);
            }
            for (i, mut row) in members {
                (row.x, row.y) = (row.x + dx, row.y + dy);
                row.whole = false;
                let (id, r) = (row.id.to_string(), fit(row.x, row.y, row.w, row.h));
                model.set_row_data(i, row);
                if commit {
                    put(&c, &id, r);
                }
            }
            if commit {
                stack_labels(&model);
            }
            return;
        }
        let before = (row.w, row.h);
        let r = keep_inside(&mut row, x, y, w, h);
        row.whole = false;
        let id = row.id.to_string();
        // The lights keep their place within a part that only moves, and the
        // pointer may be holding one of them.
        if (row.w, row.h) == before {
            model.set_row_data(index as usize, row);
        } else {
            show_turn(&model, index as usize, row);
        }
        if commit {
            stack_labels(&model);
            remember(&c);
            put(&c, &id, r);
        }
    });

    let marker = mark_light(ctx, &edited);
    let show_mark = marker.clone();
    let (c, model) = (ctx.clone(), places.clone());
    g.on_mark(move |index, more| {
        let ui = c.ui();
        let g = ui.global::<Devices>();
        mark(&model, index as usize, g.get_picked() as usize, more);
        // A click that takes one out of the group leaves another one chosen.
        let members = group(&model);
        let stays = members.iter().any(|(i, _)| *i == index as usize);
        g.set_picked(match members.first() {
            Some((i, _)) if !stays => *i as i32,
            _ => index,
        });
        show_group(&g, &model);
        show_mark(match &members[..] {
            [(_, row)] if row.part => Some(row.id.as_str()),
            _ => None,
        });
    });
    let show_mark = marker.clone();
    let (c, model) = (ctx.clone(), places.clone());
    g.on_mark_box(move |x1, y1, x2, y2, more, view| {
        let ui = c.ui();
        let g = ui.global::<Devices>();
        let inside = |row: &DeviceRow| {
            let (x, y) = (row.x + row.w / 2.0, row.y + row.h / 2.0);
            (x1.min(x2)..=x1.max(x2)).contains(&x) && (y1.min(y2)..=y1.max(y2)).contains(&y)
        };
        let hit = |row: &DeviceRow| (view == 0 || (view == 1) == row.in_case) && inside(row);
        // A keyboard below the fans is not what the box was meant for.
        let parts = model.iter().any(|row| row.part && hit(&row));
        // A group is moved on one canvas, either the case or the desk.
        let here = |row: &DeviceRow| view == 0 || (view == 1) == row.in_case;
        let mut first = None;
        for (i, mut row) in model.iter().enumerate() {
            let marked = hit(&row) && (row.part || !parts) || more && row.marked && here(&row);
            if marked && first.is_none() {
                first = Some(i);
            }
            if row.marked != marked {
                row.marked = marked;
                model.set_row_data(i, row);
            }
        }
        if let Some(first) = first {
            g.set_picked(first as i32);
        }
        show_group(&g, &model);
        show_mark(None);
    });
    let show_mark = marker.clone();
    let (c, model) = (ctx.clone(), places.clone());
    g.on_unmark(move || {
        for (i, mut row) in group(&model) {
            row.marked = false;
            model.set_row_data(i, row);
        }
        show_group(&c.ui().global::<Devices>(), &model);
        show_mark(None);
    });

    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    let known = shapes.clone();
    g.on_arrange(move || {
        at.set(Some(Instant::now()));
        remember(&c);
        for (id, r) in arranged(&c.slice("devices"), &known.borrow().layouts) {
            let row = model.iter().position(|row| row.id == id);
            let Some((i, mut row)) = row.and_then(|i| Some((i, model.row_data(i)?))) else {
                continue;
            };
            (row.x, row.y, row.w, row.h) = (r.x, r.y, r.w, r.h);
            row.whole = false;
            show_turn(&model, i, row);
            put(&c, &id, r);
        }
        stack_labels(&model);
    });

    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    g.on_turn(move |index, turn| {
        let Some(mut row) = model.row_data(index as usize) else {
            return;
        };
        at.set(Some(Instant::now()));
        turned(&mut row, turn);
        show_turn(&model, index as usize, row.clone());
        remember(&c);
        put_turn(&c, &row);
    });

    // The row as it was when the handle was picked up, so that a turn back
    // ends where it began.
    let start: Rc<RefCell<Option<DeviceRow>>> = Rc::default();
    let (model, at, first) = (places.clone(), edited.clone(), start.clone());
    g.on_turning(move |index, degrees| {
        let Some(row) = model.row_data(index as usize) else {
            return;
        };
        at.set(Some(Instant::now()));
        let mut first = first.borrow_mut();
        if first.as_ref().is_none_or(|f| f.id != row.id) {
            *first = Some(row);
        }
        let mut row = first.clone().expect("set above");
        turn_to(&mut row, snapped(degrees));
        show_turn(&model, index as usize, row);
    });
    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    g.on_turn_done(move |index| {
        if start.borrow_mut().take().is_some() {
            if let Some(row) = model.row_data(index as usize) {
                at.set(Some(Instant::now()));
                remember(&c);
                put_turn(&c, &row);
            }
        }
    });
    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    g.on_type_angle(move |index, text| {
        let degrees = text.trim().trim_end_matches('°').trim().parse::<i32>();
        let (Ok(degrees), Some(mut row)) = (degrees, model.row_data(index as usize)) else {
            return;
        };
        at.set(Some(Instant::now()));
        turn_to(&mut row, degrees);
        show_turn(&model, index as usize, row.clone());
        remember(&c);
        put_turn(&c, &row);
    });

    let (c, model, at) = (ctx.clone(), places.clone(), edited.clone());
    let known = shapes.clone();
    g.on_split(move |index, apart| {
        let Some(row) = model.row_data(index as usize) else {
            return;
        };
        let id = device_id(&row.id);
        let known = known.borrow();
        let Some(layout) = known.layouts.get(id) else {
            return;
        };
        let (pad, rest) = number_pad(layout);
        // The pad may be the one that is chosen.
        let Some(row) = model.iter().find(|r| r.id == id) else {
            return;
        };
        at.set(None);
        remember(&c);
        c.ui()
            .global::<Devices>()
            .set_picked(model.iter().position(|r| r.id == id).unwrap_or_default() as i32);
        let params = if apart {
            let place = |leds: &[usize]| part_of(&row, layout, leds);
            let block =
                json!({ "leds": pad, "region": place(&pad), "orientation": turn_params(&row) });
            json!({ "id": id, "region": place(&rest), "block": block })
        } else {
            json!({ "id": id, "region": whole_of(&row, layout, &rest) })
        };
        c.act("devices.split", params, "");
    });
    let (c, at) = (ctx.clone(), edited.clone());
    g.on_undo(move || {
        // The earlier placement replaces what was just dragged.
        at.set(None);
        c.act("layouts.undo", Value::Null, "");
    });

    let c = ctx.clone();
    g.on_save_layout(move |name| {
        let name = name.trim();
        if !name.is_empty() {
            let done = tf("layout.savedAs", &[("name", name)]);
            c.act("layouts.save", json!({ "name": name }), done);
        }
    });
    let (c, at) = (ctx.clone(), edited.clone());
    g.on_load_layout(move |name| {
        // The loaded placement replaces what was just dragged.
        at.set(None);
        let done = tf("layout.loaded", &[("name", &name)]);
        c.act("layouts.load", json!({ "name": name.as_str() }), done);
    });
    let c = ctx.clone();
    g.on_delete_layout(move |name| c.act("layouts.delete", json!({ "name": name.as_str() }), ""));

    let c = ctx.clone();
    g.on_export_layout(move |name| layout_file::export(&c, &name));
    let c = ctx.clone();
    g.on_import_layout(move || layout_file::import(&c));

    let c = ctx.clone();
    g.on_light_test(move |id| {
        let params = json!({ "devices": [id.as_str()] });
        c.call("modules.light_test", params, |ctx, reply| match reply {
            Ok(_) | Err(CallError::Superseded) => {}
            // The service refuses only devices that are gone.
            Err(CallError::Rpc { .. }) => ctx.toast_error(&t("devices.testFailed")),
            Err(error) => ctx.fail(&error),
        });
    });
    let setup = |method: &'static str| {
        let c = ctx.clone();
        move |key: slint::SharedString| c.act(method, json!({ "keys": [key.as_str()] }), "")
    };
    g.on_setup_start(setup("modules.setup.start"));
    g.on_setup_retry(setup("modules.setup.retry"));
    g.on_setup_forget(setup("modules.forget"));

    let board = Board {
        places,
        shapes,
        edited: edited.clone(),
    };
    ctx.on_slice(move |ctx, slice, value| match slice {
        "devices" => {
            let busy = edited.get().is_some_and(|at| at.elapsed() < EDIT_GRACE);
            let list = value.as_array().map(Vec::as_slice).unwrap_or_default();
            let setup = ctx.slice("modules_setup");
            let device = |d| {
                let mut row = row(d);
                row.setup = ready_key(&setup, &row.id).unwrap_or_default().into();
                row
            };
            show(&rows, list.iter().map(device).collect(), busy);
            show_setup(ctx);
            load_shapes(ctx, &board, list);
            show_places(ctx, &board);
        }
        "layout_history" => {
            let ui = ctx.ui();
            ui.global::<Devices>().set_can_undo(value["undo"] == true);
        }
        "layouts" => {
            let names: Vec<SharedString> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| Some(n.as_str()?.into()))
                .collect();
            let ui = ctx.ui();
            let g = ui.global::<Devices>();
            // Null without storage (`--no-state`).
            g.set_can_save_layouts(value.is_array());
            g.set_layouts(ModelRc::new(VecModel::from(names)));
        }
        "modules_setup" => {
            for (i, mut row) in rows.iter().enumerate() {
                let key = ready_key(value, &row.id).unwrap_or_default();
                if row.setup != key {
                    row.setup = key.into();
                    rows.set_row_data(i, row);
                }
            }
            show_setup(ctx);
        }
        _ => {}
    });
}

/// The controller, header and part in an id such as `part:0b05:19af:2:3`.
fn part_params(id: &str) -> Option<Value> {
    let parts: Vec<&str> = id.strip_prefix("part:")?.split(':').collect();
    let [vid, pid, header, part] = parts[..] else {
        return None;
    };
    Some(json!({
        "key": format!("{vid}:{pid}"),
        "header": header.parse::<usize>().ok()?,
        "part": part.parse::<usize>().ok()?,
    }))
}

/// The device behind an id on the layout.
fn device_id(id: &str) -> &str {
    id.strip_prefix(OWN)
        .or_else(|| id.strip_prefix(BLOCK))
        .unwrap_or(id)
}

/// Before the id of a device: its LEDs that are placed apart.
const BLOCK: &str = "block:";

/// The placement before this change can be brought back.
fn remember(ctx: &Ctx) {
    ctx.act("layouts.remember", Value::Null, "");
}

/// The LEDs on the number pad of a keyboard, and the others. Empty without one.
fn number_pad(layout: &LedLayout) -> (Vec<usize>, Vec<usize>) {
    (0..layout.len()).partition(|i| {
        let name = layout.leds[*i].name.to_lowercase();
        ["number pad", "numpad", "num lock"]
            .iter()
            .any(|part| name.contains(part))
    })
}

/// Width and height that some LEDs take of a device, as it is turned.
fn share(row: &DeviceRow, leds: Region) -> (f32, f32) {
    if (row.rotation + 45) / 90 % 2 == 0 {
        (leds.w, leds.h)
    } else {
        (leds.h, leds.w)
    }
}

/// The place that some LEDs of a drawn device have within it.
fn part_of(row: &DeviceRow, layout: &LedLayout, leds: &[usize]) -> Region {
    let all = region(row);
    let b = layout.bounds(leds).unwrap_or_default();
    let (w, h) = share(row, b);
    let (x, y) = orientation(row).place(b.x + b.w / 2.0, b.y + b.h / 2.0, all);
    let (w, h) = (w * all.w, h * all.h);
    fit(x - w / 2.0, y - h / 2.0, w, h)
}

/// The place of the whole device, of which `row` shows only these LEDs.
fn whole_of(row: &DeviceRow, layout: &LedLayout, leds: &[usize]) -> Region {
    if row.whole {
        return Region::FULL;
    }
    let b = layout.bounds(leds).unwrap_or_default();
    let (w, h) = share(row, b);
    let (w, h) = (row.w / w, row.h / h);
    let scale = (1.0 / w.max(h)).min(1.0);
    let (w, h) = (w * scale, h * scale);
    let at = Region {
        x: 0.0,
        y: 0.0,
        w,
        h,
    };
    let (x, y) = orientation(row).place(b.x + b.w / 2.0, b.y + b.h / 2.0, at);
    let (x, y) = (row.x + row.w / 2.0 - x, row.y + row.h / 2.0 - y);
    keep_inside(&mut row.clone(), x, y, w, h)
}

/// The controller whose own lights have this id.
fn own_key(devices: &Value, id: &str) -> Option<String> {
    let id = id.strip_prefix(OWN)?;
    let device = devices.as_array()?.iter().find(|d| d["info"]["id"] == id)?;
    let number = |field: &str| device["info"][field].as_u64();
    let (vid, pid) = (number("usb_vid")?, number("usb_pid")?);
    Some(format!("{vid:04x}:{pid:04x}"))
}

/// How the devices look, and where those are drawn that have no place yet.
#[derive(Default)]
struct Shapes {
    layouts: HashMap<String, LedLayout>,
    spots: HashMap<String, Region>,
    asked: HashSet<String>,
}

/// What it takes to redraw the layout.
#[derive(Clone)]
struct Board {
    places: Rc<VecModel<DeviceRow>>,
    shapes: Rc<RefCell<Shapes>>,
    edited: Rc<Cell<Option<Instant>>>,
}

fn show_places(ctx: &Ctx, board: &Board) {
    let busy = (board.edited.get()).is_some_and(|at| at.elapsed() < EDIT_GRACE);
    let devices = ctx.slice("devices");
    let list = devices.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut next = placed(&mut board.shapes.borrow_mut(), list);
    // Fans and strips are small and often lie on top of a keyboard.
    next.sort_by_key(|r| r.part);
    let ui = ctx.ui();
    let g = ui.global::<Devices>();
    g.set_fans(next.iter().filter(|r| r.fan).count() as i32);
    g.set_mixed(next.iter().any(|r| r.in_case) && next.iter().any(|r| !r.in_case));
    show(&board.places, next, busy);
    show_group(&g, &board.places);
}

/// Whether a place differs from that of the row by more than a click moves it.
fn changed(row: &DeviceRow, x: f32, y: f32, w: f32, h: f32) -> bool {
    let pairs = [(x, row.x), (y, row.y), (w, row.w), (h, row.h)];
    pairs.iter().any(|(a, b)| (a - b).abs() >= 0.005)
}

/// The size at which a device is drawn that has none yet, from the grid of its
/// LEDs and how large its kind is next to the others.
fn own_size(kind: &str, columns: u16, lines: u16) -> (f32, f32) {
    // The long side in heights of the canvas, and the least the short one is of it.
    let (long, least) = match kind.to_lowercase().as_str() {
        "keyboard" => (0.75, 0.3),
        "mouse" => (0.25, 0.6),
        "memory" => (0.35, 0.2),
        "headset" => (0.25, 0.8),
        _ => (0.45, 0.2),
    };
    let (columns, lines) = (f32::from(columns.max(1)), f32::from(lines.max(1)));
    let short = long * (columns.min(lines) / columns.max(lines)).max(least);
    // The few LEDs of a mouse say nothing about its shape, and it stands upright.
    let upright = lines > columns || kind.eq_ignore_ascii_case("mouse");
    let (w, h) = if upright {
        (short, long)
    } else {
        (long, short)
    };
    ((w / CANVAS_ASPECT).max(MIN_SIZE), h.max(MIN_SIZE))
}

/// A spot of this size that covers as little as possible of what is there, from
/// the bottom left.
fn free_spot((w, h): (f32, f32), taken: &[Region]) -> Region {
    const STEP: f32 = 0.02;
    let both = |a: f32, a_size: f32, b: f32, b_size: f32| {
        // With a little air in between.
        ((a + a_size).min(b + b_size) - a.max(b) + STEP / 2.0).max(0.0)
    };
    let covered = |x: f32, y: f32| -> f32 {
        let area = |r: &Region| both(x, w, r.x, r.w) * both(y, h, r.y, r.h);
        taken.iter().map(area).sum()
    };
    let steps = |size: f32| (0..=((1.0 - size) / STEP) as usize).map(|i| i as f32 * STEP);
    let mut best = (f32::MAX, fit(0.0, 1.0, w, h));
    for up in steps(h) {
        for x in steps(w) {
            let y = 1.0 - h - up;
            let covers = covered(x, y);
            if covers + 1e-6 < best.0 {
                best = (covers, fit(x, y, w, h));
            }
        }
    }
    best.1
}

/// The entries of the layout, with a spot for each device that fills the canvas.
fn placed(shapes: &mut Shapes, devices: &[Value]) -> Vec<DeviceRow> {
    let mut rows: Vec<_> = devices.iter().flat_map(place_rows).collect();
    for device in devices {
        add_block(&mut rows, device);
    }
    let mut taken: Vec<(Region, bool)> = Vec::new();
    for row in rows.iter().filter(|r| r.part || !r.whole) {
        taken.push((region(row), row.in_case));
    }
    let spots = &shapes.spots;
    let waiting = rows.iter().filter(|r| r.whole && !r.part);
    taken.extend(waiting.filter_map(|r| Some((*spots.get(r.id.as_str())?, r.in_case))));
    for row in rows.iter_mut().filter(|r| !r.part) {
        let layout = shapes.layouts.get(device_id(&row.id));
        let (pad, rest) = match layout {
            Some(layout) if row.kind.eq_ignore_ascii_case("keyboard") => number_pad(layout),
            _ => Default::default(),
        };
        row.can_split = !row.split && !pad.is_empty() && !rest.is_empty();
        // What the row shows when the device is in two.
        let leds = if row.id.starts_with(BLOCK) { pad } else { rest };
        let grid = match layout {
            Some(layout) if row.split => {
                let b = layout.bounds(&leds).unwrap_or_default();
                let cells = |share: f32, all: u16| (share * f32::from(all)).round() as u16;
                (cells(b.w, layout.width), cells(b.h, layout.height))
            }
            layout => layout.map_or((1, 1), |l| (l.width, l.height)),
        };
        (row.columns, row.lines) = (i32::from(grid.0), i32::from(grid.1));
        if row.whole {
            let spot = match shapes.spots.get(row.id.as_str()) {
                Some(spot) => *spot,
                None => {
                    // Case and desk are drawn on canvases of their own.
                    let here = taken.iter().filter(|t| t.1 == row.in_case);
                    let here: Vec<_> = here.map(|t| t.0).collect();
                    let spot = free_spot(own_size(&row.kind, grid.0, grid.1), &here);
                    taken.push((spot, row.in_case));
                    if layout.is_some() {
                        // It stays there while others are moved.
                        shapes.spots.insert(row.id.to_string(), spot);
                    }
                    spot
                }
            };
            (row.x, row.y, row.w, row.h) = (spot.x, spot.y, spot.w, spot.h);
            // The spot is that of the device as it stands upright.
            let turned = std::mem::take(&mut row.rotation);
            turn_to(row, turned);
        }
        if let Some(layout) = layout {
            row.dots = if row.split {
                dots(
                    row,
                    leds.iter().copied().zip(layout.normalized_within(&leds)),
                )
            } else {
                let leds = (0..layout.len()).filter_map(|i| Some((i, layout.normalized_pos(i)?)));
                dots(row, leds)
            };
        }
    }
    rows
}

/// The LEDs that are placed apart get a row of their own.
fn add_block(rows: &mut Vec<DeviceRow>, device: &Value) {
    let block = serde_json::from_value::<Block>(device["block"].clone());
    let id = device["info"]["id"].as_str().unwrap_or_default();
    let at = rows.iter().position(|r| r.id == id);
    let (Ok(block), Some(at)) = (block, at) else {
        return;
    };
    rows[at].split = true;
    let (r, turn) = (block.region, block.orientation);
    let row = DeviceRow {
        id: format!("{BLOCK}{id}").into(),
        name: t("layout.numpad").into(),
        whole: false,
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        rotation: json!(turn)["rotation"].as_i64().unwrap_or(0) as i32,
        flip_x: turn.flip_x,
        flip_y: turn.flip_y,
        ..rows[at].clone()
    };
    rows.insert(at + 1, row);
}

/// Asks where the LEDs of the devices are, once for each.
fn load_shapes(ctx: &Ctx, board: &Board, devices: &[Value]) {
    for device in devices {
        let id = device["info"]["id"].as_str().unwrap_or_default();
        let leds = device["leds"].as_u64().unwrap_or(0) as usize;
        if leds == 0 || !part_sources(device).is_empty() {
            continue;
        }
        let mut known = board.shapes.borrow_mut();
        // Some devices tell their LEDs only once they are connected.
        if known.layouts.get(id).is_some_and(|l| l.len() != leds) {
            known.layouts.remove(id);
            known.asked.remove(id);
        }
        if !known.asked.insert(id.to_owned()) {
            continue;
        }
        drop(known);
        let (board, id) = (board.clone(), id.to_owned());
        ctx.call("devices.layout", json!({ "id": id }), move |ctx, reply| {
            let layout = reply.ok().and_then(|l| serde_json::from_value(l).ok());
            // An older service does not know this; then the LEDs are in a row.
            let layout = layout.unwrap_or_else(|| LedLayout::strip(leds as u16));
            if layout.len() == leds {
                board.shapes.borrow_mut().layouts.insert(id, layout);
                show_places(ctx, &board);
            }
        });
    }
}

/// The rows that are chosen together.
fn group(model: &VecModel<DeviceRow>) -> Vec<(usize, DeviceRow)> {
    model.iter().enumerate().filter(|(_, r)| r.marked).collect()
}

/// Takes a click on a row. With `more` it joins the others or leaves them.
/// Without, a row of the group keeps it, so that the group can be dragged.
fn mark(model: &VecModel<DeviceRow>, index: usize, picked: usize, more: bool) {
    let alone = group(model).is_empty();
    let Some(clicked) = model.row_data(index) else {
        return;
    };
    if !more && clicked.marked {
        return;
    }
    for (i, mut row) in model.iter().enumerate() {
        let marked = if !more {
            i == index
        } else if i == index {
            !row.marked || alone
        } else {
            // The one that was chosen before starts the group.
            // Case and desk are canvases of their own.
            (row.marked || alone && i == picked) && row.in_case == clicked.in_case
        };
        if row.marked != marked {
            row.marked = marked;
            model.set_row_data(i, row);
        }
    }
}

fn show_group(g: &Devices, model: &VecModel<DeviceRow>) {
    let names: Vec<_> = group(model).into_iter().map(|(_, r)| r.name).collect();
    g.set_group(if names.len() > 1 {
        names.join(", ").into()
    } else {
        SharedString::new()
    });
}

/// How far a group can go, so that all of it stays on the canvas.
fn shift(places: &[(f32, f32, f32, f32)], dx: f32, dy: f32) -> (f32, f32) {
    let limit = |d: f32, ends: &[(f32, f32)]| {
        let low = ends.iter().map(|e| e.0).fold(1.0f32, f32::min);
        let high = ends.iter().map(|e| e.1).fold(0.0f32, f32::max);
        d.max(-low).min((1.0 - high).max(0.0))
    };
    let across: Vec<_> = places.iter().map(|p| (p.0, p.0 + p.2)).collect();
    let down: Vec<_> = places.iter().map(|p| (p.1, p.1 + p.3)).collect();
    (limit(dx, &across), limit(dy, &down))
}

/// Sends the new place of a device or part.
fn put(ctx: &Ctx, id: &str, r: Region) {
    if let Some(id) = id.strip_prefix(BLOCK) {
        ctx.act("devices.place_block", json!({ "id": id, "region": r }), "");
        return;
    }
    match part_params(id) {
        Some(mut params) => {
            params["region"] = json!(r);
            ctx.act("mainboard_rgb.place", params, "");
        }
        None => ctx.act(
            "devices.set_region",
            json!({ "id": device_id(id), "x": r.x, "y": r.y, "w": r.w, "h": r.h }),
            "",
        ),
    }
}

/// Lights one ring after the other and lets the user click where it is, which
/// tells the order in which they are wired.
#[derive(Default)]
struct Order {
    /// The rings in the order of the cable.
    rings: Vec<String>,
    /// The places clicked so far, as ids of the rings that had them.
    clicked: Vec<String>,
}

impl Order {
    /// Takes a click; `true` once every ring has its place.
    fn click(&mut self, id: &str) -> bool {
        let known = self.rings.iter().any(|r| r == id);
        if known && !self.clicked.iter().any(|c| c == id) {
            self.clicked.push(id.to_owned());
        }
        // The last one needs no question.
        if self.clicked.len() + 1 == self.rings.len() {
            let left = |r: &&String| !self.clicked.contains(r);
            let last = self.rings.iter().find(left).cloned();
            self.clicked.extend(last);
        }
        self.clicked.len() >= self.rings.len()
    }
}

/// Lights the part, or with `on: false` ends that.
fn light(ctx: &Ctx, id: &str, on: bool) {
    let devices = ctx.slice("devices");
    let parts = devices.as_array().into_iter().flatten();
    let parts: Vec<_> = parts.flat_map(part_sources).collect();
    let header = id.rsplit_once(':').map_or("", |(header, _)| header);
    let first = parts
        .iter()
        .filter(|p| p.id.rsplit_once(':').is_some_and(|(h, _)| h == header))
        .filter_map(|p| p.real.first())
        .min();
    let part = parts.iter().find(|p| p.id == id);
    let (Some(part), Some(first), Some(mut params)) = (part, first, part_params(id)) else {
        return;
    };
    params["start"] = json!(part.real.first().map_or(0, |start| start - first));
    params["count"] = json!(if on { part.real.len() } else { 0 });
    ctx.act("mainboard_rgb.light", params, "");
}

/// Marks the start of a clicked part on the real one, until
/// another place is clicked, the page is left or nothing happens for a while.
fn mark_light(ctx: &Ctx, edited: &Rc<Cell<Option<Instant>>>) -> impl Fn(Option<&str>) + Clone {
    /// Well within the time that the service lights a part for.
    const AGAIN: Duration = Duration::from_secs(3);
    /// Long enough to walk around the computer and look.
    const IDLE: Duration = Duration::from_secs(60);
    let send = |c: &Ctx, id: &str, on: bool| {
        let own = || own_key(&c.slice("devices"), id).map(|key| json!({ "key": key, "header": 0 }));
        let Some(mut params) = part_params(id).or_else(own) else {
            return;
        };
        if on && id.starts_with(OWN) {
            params["onboard"] = json!(true);
        } else if on {
            params["mark"] = json!(true);
        } else {
            (params["start"], params["count"]) = (json!(0), json!(0));
        }
        // A board that cannot light the part now is no reason for a message.
        c.call("mainboard_rgb.light", params, |_, _| {});
    };
    let timer = Rc::new(slint::Timer::default());
    let (c, edited) = (ctx.clone(), edited.clone());
    move |id| {
        let ui = c.ui();
        let g = ui.global::<Devices>();
        let before = g.get_lit();
        let Some(id) = id else {
            timer.stop();
            if !before.is_empty() {
                g.set_lit(SharedString::new());
                send(&c, &before, false);
            }
            return;
        };
        g.set_lit(id.into());
        send(&c, id, true);
        let (c, edited, clicked) = (c.clone(), edited.clone(), Instant::now());
        let own = Rc::downgrade(&timer);
        timer.start(slint::TimerMode::Repeated, AGAIN, move || {
            let ui = c.ui();
            let g = ui.global::<Devices>();
            let lit = g.get_lit();
            let last = edited.get().map_or(clicked, |at| at.max(clicked));
            let here = c.page() == 1 && g.get_tab() == 1 && g.get_finding() == 0;
            if here && last.elapsed() < IDLE {
                send(&c, &lit, true);
                return;
            }
            g.set_lit(SharedString::new());
            if g.get_finding() == 0 {
                send(&c, &lit, false);
            }
            if let Some(timer) = own.upgrade() {
                timer.stop();
            }
        });
    }
}

fn order_calls(ctx: &Ctx, model: &Rc<VecModel<DeviceRow>>, edited: &Rc<Cell<Option<Instant>>>) {
    /// Well within the time that the service lights a part for.
    const AGAIN: Duration = Duration::from_secs(3);
    let state: Rc<RefCell<Order>> = Rc::default();
    let timer = Rc::new(slint::Timer::default());
    let ui = ctx.ui();
    let g = ui.global::<Devices>();

    let show = {
        let (c, model, state) = (ctx.clone(), model.clone(), state.clone());
        Rc::new(move || {
            let state = state.borrow();
            for (i, mut row) in model.iter().enumerate() {
                let taken = state.clicked.iter().any(|id| *id == row.id.as_str());
                if row.taken != taken {
                    row.taken = taken;
                    model.set_row_data(i, row);
                }
            }
            let step = if state.rings.is_empty() {
                0
            } else {
                state.clicked.len() as i32 + 1
            };
            c.ui().global::<Devices>().set_finding(step);
            if let Some(id) = state.rings.get(state.clicked.len()) {
                light(&c, id, true);
            }
        })
    };
    let stop = {
        let (c, state, timer, show) = (ctx.clone(), state.clone(), timer.clone(), show.clone());
        Rc::new(move || {
            timer.stop();
            let order = std::mem::take(&mut *state.borrow_mut());
            if let Some(id) = order.rings.first() {
                light(&c, id, false);
            }
            show();
            order
        })
    };

    let (c, m, s, end) = (ctx.clone(), model.clone(), state.clone(), stop.clone());
    let again = show.clone();
    g.on_find_order(move || {
        *s.borrow_mut() = Order {
            rings: m
                .iter()
                .filter(|r| r.fan)
                .map(|r| r.id.to_string())
                .collect(),
            clicked: Vec::new(),
        };
        again();
        let (c, s, end) = (c.clone(), s.clone(), end.clone());
        timer.start(slint::TimerMode::Repeated, AGAIN, move || {
            let ui = c.ui();
            if c.page() != 1 || ui.global::<Devices>().get_tab() != 1 {
                end();
                return;
            }
            let s = s.borrow();
            if let Some(id) = s.rings.get(s.clicked.len()) {
                light(&c, id, true);
            }
        });
    });
    let end = stop.clone();
    g.on_stop_order(move || {
        end();
    });
    let (c, m, at) = (ctx.clone(), model.clone(), edited.clone());
    g.on_found(move |index| {
        let Some(row) = m.row_data(index as usize) else {
            return;
        };
        if !state.borrow_mut().click(&row.id) {
            show();
            return;
        }
        let order = stop();
        at.set(Some(Instant::now()));
        remember(&c);
        for (i, old) in reordered(&m.iter().collect::<Vec<_>>(), &order) {
            let mut row = m.row_data(i).expect("a row of the model");
            if (row.x, row.y, row.w, row.h) != (old.x, old.y, old.w, old.h) {
                (row.x, row.y, row.w, row.h) = (old.x, old.y, old.w, old.h);
                (row.rotation, row.flip_x, row.flip_y) = (old.rotation, old.flip_x, old.flip_y);
                if let Some(mut params) = part_params(&row.id) {
                    params["region"] = json!({ "x": row.x, "y": row.y, "w": row.w, "h": row.h });
                    params["orientation"] = turn_params(&row);
                    c.act("mainboard_rgb.place", params, "");
                }
                m.set_row_data(i, row);
            }
        }
        c.toast(&t("layout.order.done"));
    });
}

/// Per ring its row and the row whose place it takes.
fn reordered(rows: &[DeviceRow], order: &Order) -> Vec<(usize, DeviceRow)> {
    let find = |id: &String| rows.iter().position(|r| r.id == id.as_str());
    let pairs = order.rings.iter().zip(&order.clicked);
    pairs
        .filter_map(|(ring, place)| Some((find(ring)?, rows[find(place)?].clone())))
        .collect()
}

/// Colours the drawn LEDs of the parts from the effect behind them.
/// Colours that the service says are shown count; the effect fills in.
pub fn light_dots(ui: &AppWindow, main: &Canvas, lively: &Canvas, shown: &crate::live::Frames) {
    let g = ui.global::<Devices>();
    let lit = g.get_lit();
    for row in g.get_places().iter() {
        let own = row.id == lit && row.id.starts_with(OWN);
        // As the service does it.
        let kinds = ["Keyboard", "Mouse", "Headset"];
        let canvas = match kinds.contains(&row.kind.as_str()) {
            true => lively,
            false => main,
        };
        let marks = if row.id == lit && !own {
            freergb_core::start_marks(row.dots.row_count())
        } else {
            Vec::new()
        };
        // A marked part dims the others, which the service does as well.
        let real = lit.is_empty().then(|| shown.get(row.device.as_str()));
        let turned = orientation(&row);
        for (i, mut dot) in row.dots.iter().enumerate() {
            let c = match marks.get(i) {
                Some(Mark::Start) => Rgb::WHITE,
                Some(Mark::Next) => Rgb::GREEN,
                Some(Mark::Off) => Rgb::BLACK,
                None if own => Rgb::WHITE,
                None => {
                    let real = real.flatten().and_then(|c| c.get(dot.led as usize));
                    let c = if let Some(c) = real {
                        *c
                    } else if row.whole {
                        let raw = (dot.own_x, dot.own_y);
                        let (x, y) = turned.place(raw.0, raw.1, Region::FULL);
                        canvas.sample(x, y)
                    } else {
                        canvas.sample(row.x + dot.x * row.w, row.y + dot.y * row.h)
                    };
                    c.scaled(if lit.is_empty() || !row.part {
                        1.0
                    } else {
                        0.1
                    })
                }
            };
            let [r, g, b] = c.to_array();
            let c = slint::Color::from_rgb_u8(r, g, b);
            if dot.c != c {
                dot.c = c;
                row.dots.set_row_data(i, dot);
            }
        }
    }
}

/// Where LEDs lie within the place of a device or part, as it is turned.
/// `leds` holds their numbers and where they are on the device itself.
fn dots(row: &DeviceRow, leds: impl Iterator<Item = (usize, (f32, f32))>) -> ModelRc<Dot> {
    let turned = orientation(row);
    let region = region(row);
    let dot = |(led, (own_x, own_y))| {
        let (x, y) = turned.place(own_x, own_y, region);
        Dot {
            x: (x - region.x) / region.w,
            y: (y - region.y) / region.h,
            own_x,
            own_y,
            led: led as i32,
            c: slint::Color::default(),
        }
    };
    ModelRc::new(VecModel::from(leds.map(dot).collect::<Vec<_>>()))
}

/// The dots of a device as [`dots`] takes them.
fn own_dots(row: &DeviceRow) -> impl Iterator<Item = (usize, (f32, f32))> {
    let all: Vec<_> = row.dots.iter().collect();
    all.into_iter()
        .map(|d| (d.led as usize, (d.own_x, d.own_y)))
}

fn region(row: &DeviceRow) -> Region {
    Region {
        x: row.x,
        y: row.y,
        w: row.w,
        h: row.h,
    }
}

/// Where the LEDs of a part lie within it before it is turned.
fn spots(row: &DeviceRow, count: usize) -> impl Iterator<Item = (f32, f32)> {
    let ring = row.ring;
    (0..count).map(move |i| {
        if ring {
            freergb_core::ring_position(i, count)
        } else {
            freergb_core::line_position(i, count)
        }
    })
}

fn orientation(row: &DeviceRow) -> Orientation {
    serde_json::from_value(turn_params(row)).unwrap_or_default()
}

fn turn_params(row: &DeviceRow) -> Value {
    json!({ "rotation": row.rotation, "flip_x": row.flip_x, "flip_y": row.flip_y })
}

/// The entries of the layout for one device: a motherboard shows its parts and
/// its own lights, each at its own place.
fn place_rows(device: &Value) -> Vec<DeviceRow> {
    let parts = part_sources(device);
    if parts.is_empty() {
        return vec![row(device)];
    }
    let info_id = device["info"]["id"].as_str().unwrap_or_default();
    let mut rows = Vec::new();
    for part in parts {
        let turn = json!(part.orientation);
        let mut row = DeviceRow {
            id: part.id.as_str().into(),
            name: part.name.as_str().into(),
            device: info_id.into(),
            detail: part.real.len().to_string().into(),
            kind: if part.id.starts_with(OWN) {
                "Board"
            } else if part.fan {
                "FanHub"
            } else if part.ring {
                "Cooler"
            } else {
                "LightingController"
            }
            .into(),
            part: true,
            fan: part.fan,
            ring: part.ring,
            in_case: true,
            x: part.region.x,
            y: part.region.y,
            w: part.region.w,
            h: part.region.h,
            rotation: turn["rotation"].as_i64().unwrap_or(0) as i32,
            flip_x: part.orientation.flip_x,
            flip_y: part.orientation.flip_y,
            ..DeviceRow::default()
        };
        // More would run into each other.
        row.dots = dots(
            &row,
            part.real
                .iter()
                .copied()
                .zip(spots(&row, part.real.len().min(60))),
        );
        rows.push(row);
    }
    rows
}

/// Keeps a dragged rectangle inside the canvas and at a usable size.
fn fit(x: f32, y: f32, w: f32, h: f32) -> Region {
    let (w, h) = (w.clamp(MIN_SIZE, 1.0), h.clamp(MIN_SIZE, 1.0));
    Region {
        x: x.clamp(0.0, 1.0 - w),
        y: y.clamp(0.0, 1.0 - h),
        w,
        h,
    }
}

/// Degrees by which the outline of a device is tilted (`-45..45`). A ring looks
/// the same at any angle, so its outline stays straight.
fn tilt(row: &DeviceRow) -> i32 {
    if row.ring {
        0
    } else {
        (row.rotation + 45) % 90 - 45
    }
}

/// Half the width and height on the canvas that a device takes, tilted or not.
fn half_size(row: &DeviceRow, w: f32, h: f32) -> (f32, f32) {
    let (sin, cos) = (tilt(row) as f32).to_radians().sin_cos();
    let (w, h) = (w * CANVAS_ASPECT, h);
    let across = (w * cos.abs() + h * sin.abs()) / CANVAS_ASPECT;
    let down = w * sin.abs() + h * cos.abs();
    (across.max(w / CANVAS_ASPECT) / 2.0, down.max(h) / 2.0)
}

/// The place that a device takes on the canvas with its tilted outline.
fn outer(row: &DeviceRow) -> (f32, f32, f32, f32) {
    let (across, down) = half_size(row, row.w, row.h);
    let (x, y) = (row.x + row.w / 2.0, row.y + row.h / 2.0);
    (x - across, y - down, 2.0 * across, 2.0 * down)
}

/// Moves a device to a place, with a tilted outline inside the canvas as well.
fn keep_inside(row: &mut DeviceRow, x: f32, y: f32, w: f32, h: f32) -> Region {
    let mut r = fit(x, y, w, h);
    if tilt(row) != 0 {
        let (across, down) = half_size(row, r.w, r.h);
        let scale = (0.5 / across.max(down)).min(1.0);
        let (across, down) = (across * scale, down * scale);
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (cx, cy) = (cx.clamp(across, 1.0 - across), cy.clamp(down, 1.0 - down));
        let (w, h) = (r.w * scale, r.h * scale);
        r = fit(cx - w / 2.0, cy - h / 2.0, w, h);
    }
    (row.x, row.y, row.w, row.h) = (r.x, r.y, r.w, r.h);
    r
}

/// Places every device where the lighting preview would draw it, with the case
/// and the desk each on their own canvas.
fn arranged(devices: &Value, shapes: &HashMap<String, LedLayout>) -> Vec<(String, Region)> {
    let in_case =
        |s: &scene::Source| !s.parts.is_empty() || scene::in_case(&s.kind, &s.name, &s.vendor);
    let (case, desk): (Vec<_>, Vec<_>) = sources(devices).into_iter().partition(in_case);
    let mut places = arranged_together(&case);
    places.extend(arranged_together(&desk));
    for device in devices.as_array().into_iter().flatten() {
        let id = device["info"]["id"].as_str().unwrap_or_default();
        let at = places.iter().position(|(other, _)| other == id);
        let (Some(at), Some(layout)) = (at, shapes.get(id)) else {
            continue;
        };
        if !device["block"].is_object() {
            continue;
        }
        let r = places[at].1;
        let all = DeviceRow {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            ..row(device)
        };
        let (pad, rest) = number_pad(layout);
        places[at].1 = part_of(&all, layout, &rest);
        places.push((format!("{BLOCK}{id}"), part_of(&all, layout, &pad)));
    }
    places
}

fn arranged_together(sources: &[scene::Source]) -> Vec<(String, Region)> {
    if sources.is_empty() {
        return Vec::new();
    }
    let scene = scene::arrange(sources, STAGE_ASPECT);
    let place = |d: scene::Device| {
        let (w, h) = (scene.w, scene.h);
        (d.id, fit(d.x / w, d.y / h, d.w / w, d.h / h))
    };
    // The outline around the parts of a motherboard is not a place of its own.
    let outline = |d: &scene::Device| {
        let inside = |o: &scene::Device| o.device == d.id && o.id != d.id;
        scene.devices.iter().any(inside)
    };
    let single = scene.devices.iter().filter(|d| !outline(d));
    single.cloned().map(place).collect()
}

/// Names of devices that start at the same spot are listed below each other.
fn stack_labels(model: &VecModel<DeviceRow>) {
    let mut placed: Vec<(f32, f32)> = Vec::new();
    for (i, mut row) in model.iter().enumerate() {
        let near = |p: &&(f32, f32)| (p.0 - row.x).abs() < 0.12 && (p.1 - row.y).abs() < 0.05;
        let slot = placed.iter().filter(near).count() as i32;
        placed.push((row.x, row.y));
        if row.slot != slot {
            row.slot = slot;
            model.set_row_data(i, row);
        }
    }
}

/// Turns or mirrors a device as seen on the canvas. The service mirrors before
/// it rotates, and seen in a mirror a device is turned the other way.
fn turned(row: &mut DeviceRow, turn: Turn) {
    match turn {
        Turn::Clockwise => turn_to(row, row.rotation + 90),
        Turn::MirrorX | Turn::MirrorY => {
            turn_to(row, -row.rotation);
            if turn == Turn::MirrorX {
                row.flip_x = !row.flip_x;
            } else {
                row.flip_y = !row.flip_y;
            }
        }
    }
}

/// Turns a device to an angle. The region follows the nearest quarter turn, so
/// a device that comes to lie on its side takes its width and height along.
fn turn_to(row: &mut DeviceRow, degrees: i32) {
    let upright = |degrees: i32| (degrees + 45) / 90 % 2 == 0;
    let degrees = degrees.rem_euclid(360);
    let lies_down = upright(degrees) != upright(row.rotation);
    row.rotation = degrees;
    if row.ring || row.w >= 1.0 && row.h >= 1.0 {
        return;
    }
    let (mut x, mut y, mut w, mut h) = (row.x, row.y, row.w, row.h);
    if lies_down {
        (w, h) = (row.h / CANVAS_ASPECT, row.w * CANVAS_ASPECT);
        let scale = (1.0 / w.max(h)).min(1.0);
        (w, h) = (w * scale, h * scale);
        (x, y) = (row.x + (row.w - w) / 2.0, row.y + (row.h - h) / 2.0);
    }
    keep_inside(row, x, y, w, h);
}

/// Straight is easy to hit with the pointer.
fn snapped(degrees: f32) -> i32 {
    let straight = (degrees / 90.0).round() * 90.0;
    if (degrees - straight).abs() <= 2.0 {
        straight as i32
    } else {
        degrees.round() as i32
    }
}

fn show_turn(model: &VecModel<DeviceRow>, index: usize, mut row: DeviceRow) {
    {
        let next = dots(&row, own_dots(&row));
        // They keep their colours until the next picture.
        for (i, old) in row.dots.iter().enumerate() {
            if let Some(dot) = next.row_data(i) {
                next.set_row_data(i, Dot { c: old.c, ..dot });
            }
        }
        row.dots = next;
    }
    model.set_row_data(index, row);
}

/// Sends how a device or part is turned, and its place, which can change with it.
fn put_turn(ctx: &Ctx, row: &DeviceRow) {
    let region = fit(row.x, row.y, row.w, row.h);
    let mut turned = turn_params(row);
    match part_params(&row.id) {
        Some(mut params) => {
            params["orientation"] = turned;
            params["region"] = json!(region);
            ctx.act("mainboard_rgb.place", params, "");
        }
        None if row.id.starts_with(BLOCK) => {
            let id = device_id(&row.id);
            let params = json!({ "id": id, "region": region, "orientation": turned });
            ctx.act("devices.place_block", params, "");
        }
        None => {
            turned["id"] = json!(device_id(&row.id));
            ctx.act("devices.set_orientation", turned, "");
            if !row.whole {
                put(ctx, &row.id, region);
            }
        }
    }
}

/// Opens a prefilled issue; the user sends it. No serial number or device id.
pub fn report_url(name: &str, usb: Option<(u64, u64)>) -> String {
    let usb = usb.map_or_else(String::new, |(vid, pid)| {
        format!("USB: {vid:04x}:{pid:04x}\n")
    });
    let body = format!(
        "Device: {name}\n{usb}freeRGB: {} ({})\n\nWhat happens:\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    );
    let encode = |text: &str| -> String {
        text.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!(
        "https://github.com/leotrax3d/freeRGB/issues/new?labels=hardware-report&title={}&body={}",
        encode(&format!("Hardware report: {name}")),
        encode(&body),
    )
}

fn row(device: &Value) -> DeviceRow {
    let info = &device["info"];
    let text = |key: &str| info[key].as_str().unwrap_or_default();
    let kind = info["kind"].as_str().unwrap_or("Other");
    let (status, tone, fault) = match &device["status"] {
        Value::String(s) if s == "Connected" => ("devices.status.connected", Tone::Success, None),
        Value::Object(o) => (
            "devices.status.faulted",
            Tone::Danger,
            o.values().next().and_then(Value::as_str),
        ),
        _ => ("devices.status.disconnected", Tone::Neutral, None),
    };
    let region: Region = serde_json::from_value(device["region"].clone()).unwrap_or(Region::FULL);
    let orientation: Orientation =
        serde_json::from_value(device["orientation"].clone()).unwrap_or_default();
    let sensors: Vec<SensorRow> = device["sensors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| SensorRow {
            name: s["name"].as_str().unwrap_or_default().into(),
            unit: crate::sensors::unit(s["unit"].as_str().unwrap_or_default()).into(),
            value: s["value"]
                .as_f64()
                .map_or_else(
                    || "–".to_owned(),
                    |v| crate::sensors::with_unit(v, s["unit"].as_str().unwrap_or_default()),
                )
                .into(),
        })
        .collect();
    let leds = device["leds"].as_u64().unwrap_or(0).to_string();
    let id = info["id"].as_str().unwrap_or_default();
    DeviceRow {
        id: id.into(),
        device: id.into(),
        network: id.starts_with("net:"),
        name: info["name"].as_str().unwrap_or_default().into(),
        detail: tf(
            "layout.leds",
            &[
                ("n", &leds),
                ("vendor", info["vendor"].as_str().unwrap_or_default()),
            ],
        )
        .into(),
        slot: 0,
        part: false,
        fan: false,
        ring: false,
        in_case: scene::in_case(kind, text("name"), text("vendor")),
        whole: region.w >= 1.0 && region.h >= 1.0,
        can_split: false,
        split: false,
        columns: 0,
        lines: 0,
        taken: false,
        marked: false,
        dots: ModelRc::default(),
        lit: device["leds"].as_u64().unwrap_or(0) > 0,
        kind: scene::icon_kind(kind, text("name"), text("vendor")).into(),
        status: t(status).into(),
        tone,
        fault: fault
            .or(device["last_error"].as_str())
            .unwrap_or_default()
            .into(),
        brightness: device["brightness"].as_f64().unwrap_or(1.0) as f32,
        depth: device["gamma"].as_f64().unwrap_or(1.0) as f32,
        matches: match device["onboard"].is_object() {
            // Its headers are matched one by one.
            true if own_lights(device).is_empty() => SharedString::new(),
            true => t("cooling.sourceModel.motherboard").into(),
            false => info["name"].as_str().unwrap_or_default().into(),
        },
        matched: matching::changes_colors(&matching::read(&device["balance"])),
        sensors: ModelRc::new(VecModel::from(sensors)),
        x: region.x,
        y: region.y,
        w: region.w,
        h: region.h,
        rotation: device["orientation"]["rotation"].as_i64().unwrap_or(0) as i32,
        flip_x: orientation.flip_x,
        flip_y: orientation.flip_y,
        setup: SharedString::default(),
    }
}

fn show(model: &VecModel<DeviceRow>, mut next: Vec<DeviceRow>, busy: bool) {
    let same_ids = model.row_count() == next.len()
        && next
            .iter()
            .enumerate()
            .all(|(i, n)| model.row_data(i).is_some_and(|o| o.id == n.id));
    if !same_ids {
        model.set_vec(next);
        stack_labels(model);
        return;
    }
    for (i, new) in next.iter_mut().enumerate() {
        let Some(old) = model.row_data(i) else {
            continue;
        };
        new.slot = old.slot;
        new.taken = old.taken;
        new.marked = old.marked;
        if busy {
            // Do not pull a slider or rectangle back while the user moves it.
            new.brightness = old.brightness;
            new.depth = old.depth;
            (new.x, new.y, new.w, new.h) = (old.x, old.y, old.w, old.h);
            (new.rotation, new.flip_x, new.flip_y) = (old.rotation, old.flip_x, old.flip_y);
            new.whole = old.whole;
            new.dots = dots(new, own_dots(new));
        }
        if (
            &new.name,
            &new.detail,
            &new.status,
            &new.fault,
            new.brightness,
            new.x,
            new.y,
            new.w,
            new.h,
        ) != (
            &old.name,
            &old.detail,
            &old.status,
            &old.fault,
            old.brightness,
            old.x,
            old.y,
            old.w,
            old.h,
        ) || (new.rotation, new.flip_x, new.flip_y) != (old.rotation, old.flip_x, old.flip_y)
            || new.ring != old.ring
            || new.whole != old.whole
            || (new.split, new.can_split) != (old.split, old.can_split)
            || new.dots.row_count() != old.dots.row_count()
            || new.depth != old.depth
            || new.matched != old.matched
            || new.matches != old.matches
            || new.setup != old.setup
            || !new.sensors.iter().eq(old.sensors.iter())
        {
            model.set_row_data(i, new.clone());
        }
    }
    if !busy {
        stack_labels(model);
    }
}

pub fn setup_row(card: &Value) -> Option<SetupRow> {
    let text = |key: &str| card[key].as_str().unwrap_or_default();
    let phase = text("phase");
    let is = |key: &str| card[key] == true;
    let supported = !card["module"].is_null() && !is("builtin");
    // Built-in devices and finished ones already appear as device cards.
    if is("dismissed") || is("builtin") || phase == "ready" && !is("configured") {
        return None;
    }
    let tone = match phase {
        "ready" => Tone::Success,
        "failed" => Tone::Danger,
        "downloading" | "verifying" | "installing" | "initializing" => Tone::Warning,
        _ => Tone::Neutral,
    };
    let hint = match phase {
        "failed" => {
            let kind = card["error"]["code"].as_str().unwrap_or("other");
            let key = format!("setup.err.{kind}");
            let known = t(&key);
            if known == key {
                t("setup.err.other")
            } else {
                known
            }
        }
        "detected" if is("installed") => t("setup.card.installed"),
        "detected" => card["download_size"]
            .as_u64()
            .map_or_else(String::new, |size| {
                tf(
                    "setup.card.needs",
                    &[("size", &format!("{:.1} MB", size as f64 / 1e6))],
                )
            }),
        // The state says it all.
        _ => String::new(),
    };
    let (name, vendor) = (text("name"), text("vendor"));
    let named = name.to_lowercase().starts_with(&vendor.to_lowercase());
    let total = card["progress"]["total"].as_f64().unwrap_or(0.0);
    let progress = if phase == "downloading" && total > 0.0 {
        (card["progress"]["done"].as_f64().unwrap_or(0.0) / total) as f32
    } else {
        -1.0
    };
    Some(SetupRow {
        key: text("key").into(),
        name: name.into(),
        vendor: if named { "" } else { vendor }.into(),
        kind: scene::icon_kind(text("kind"), name, vendor).into(),
        phase: t(&format!("setup.phase.{phase}")).into(),
        tone,
        hint: hint.into(),
        progress,
        can_start: supported && phase == "detected",
        can_retry: supported && phase == "failed",
        can_forget: is("configured"),
    })
}

/// The setup card of a device that works, by its id in the service.
fn ready_key<'a>(status: &'a Value, id: &str) -> Option<&'a str> {
    let mut cards = status["cards"].as_array()?.iter();
    let card = cards.find(|c| c["phase"] == "ready" && c["engine_id"] == id)?;
    card["key"].as_str().filter(|_| card["configured"] == true)
}

/// Setup cards of devices that the page does not show as a device already.
fn show_setup(ctx: &Ctx) {
    let status = ctx.slice("modules_setup");
    let devices = ctx.slice("devices");
    let known = |card: &Value| {
        let mut ids = devices.as_array().into_iter().flatten();
        card["phase"] == "ready" && ids.any(|d| d["info"]["id"] == card["engine_id"])
    };
    let rows: Vec<_> = status["cards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|card| !known(card))
        .filter_map(setup_row)
        .collect();
    ctx.ui()
        .global::<Devices>()
        .set_setup(ModelRc::new(VecModel::from(rows)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use freergb_core::Led;

    #[test]
    fn a_group_stops_at_the_edge_and_keeps_its_spacing() {
        let places = [(0.1, 0.2, 0.2, 0.2), (0.5, 0.6, 0.3, 0.2)];
        let near = |a: (f32, f32), b: (f32, f32)| {
            assert!(
                (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5,
                "{a:?}"
            );
        };
        near(shift(&places, 0.1, -0.1), (0.1, -0.1));
        near(shift(&places, 0.9, 0.9), (0.2, 0.2));
        near(shift(&places, -0.9, -0.9), (-0.1, -0.2));
    }

    #[test]
    fn clicks_make_a_group_and_take_it_apart() {
        let row = |part| DeviceRow {
            part,
            in_case: part,
            ..DeviceRow::default()
        };
        let model = VecModel::from(vec![row(false), row(true), row(true), row(true)]);
        let marked = || group(&model).iter().map(|(i, _)| *i).collect::<Vec<_>>();
        mark(&model, 1, 0, false);
        assert_eq!(marked(), [1]);
        mark(&model, 3, 1, true);
        assert_eq!(marked(), [1, 3]);
        // Taking hold of a member keeps the group.
        mark(&model, 1, 3, false);
        assert_eq!(marked(), [1, 3]);
        mark(&model, 3, 1, true);
        assert_eq!(marked(), [1]);
        mark(&model, 2, 1, false);
        assert_eq!(marked(), [2]);
        let model = VecModel::from(vec![row(false), row(true), row(true)]);
        mark(&model, 2, 1, true);
        assert_eq!(group(&model).len(), 2, "the chosen one joins");
        let model = VecModel::from(vec![row(false), row(true), row(true)]);
        mark(&model, 2, 0, true);
        assert_eq!(group(&model).len(), 1, "a keyboard does not join fans");
    }

    #[test]
    fn devices_without_a_place_are_drawn_apart_with_their_lights() {
        let device = |id: &str, kind: &str, leds: usize| {
            json!({
                "info": {"id": id, "name": id, "kind": kind}, "leds": leds, "status": "Connected",
            })
        };
        let mut list = vec![
            device("k", "Keyboard", 132),
            device("m", "Mouse", 8),
            device("r1", "Memory", 8),
            device("r2", "Memory", 8),
        ];
        let mut shapes = Shapes::default();
        let grid = |w: u16, h: u16| {
            let leds = (0..w * h).map(|i| (i.to_string(), (i % w, i / w)));
            LedLayout::new(w, h, leds.map(|(name, pos)| Led { name, pos }).collect()).unwrap()
        };
        shapes.layouts = HashMap::from([
            ("k".into(), grid(22, 6)),
            ("m".into(), LedLayout::strip(8)),
            ("r1".into(), grid(1, 8)),
            ("r2".into(), grid(1, 8)),
        ]);
        let rows = placed(&mut shapes, &list);
        for (i, a) in rows.iter().enumerate() {
            assert!(a.whole && region(a).is_valid(), "{}", a.id);
            assert_eq!(a.dots.row_count() as u64, list[i]["leds"].as_u64().unwrap());
            for b in &rows[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                let here = a.in_case == b.in_case;
                assert!(apart || !here, "{} covers {}", a.id, b.id);
            }
        }
        assert!(
            rows[0].w * CANVAS_ASPECT > 2.0 * rows[0].h,
            "a wide keyboard"
        );
        assert!(rows[1].h > rows[1].w && rows[2].h > 3.0 * rows[2].w);
        let in_case: Vec<_> = rows.iter().map(|r| r.in_case).collect();
        assert_eq!(in_case, [false, false, true, true]);

        // Turned, it still shows the whole effect and lies down where it stood.
        list[2]["orientation"] = json!({ "rotation": 90, "flip_x": false, "flip_y": false });
        let lying = placed(&mut shapes, &list);
        assert!(lying[2].whole && lying[2].w * CANVAS_ASPECT > 2.0 * lying[2].h);
        list[2]["orientation"] = Value::Null;

        // A click keeps it whole, and moving one leaves the others where they are.
        assert!(!changed(
            &rows[0], rows[0].x, rows[0].y, rows[0].w, rows[0].h
        ));
        list[0]["region"] = json!({ "x": 0.5, "y": 0.0, "w": 0.4, "h": 0.2 });
        let moved = placed(&mut shapes, &list);
        assert!(!moved[0].whole);
        assert_eq!((moved[0].x, moved[0].w), (0.5, 0.4));
        for (a, b) in rows.iter().zip(&moved).skip(1) {
            assert_eq!((a.x, a.y), (b.x, b.y));
        }
    }

    #[test]
    fn a_number_pad_comes_off_without_moving_and_goes_back() {
        let leds = (0..8u16).map(|x| Led {
            name: if x < 6 {
                format!("Key: {x}")
            } else {
                format!("Key: Number Pad {x}")
            },
            pos: (x, x % 2),
        });
        let layout = LedLayout::new(8, 2, leds.collect()).unwrap();
        let (pad, rest) = number_pad(&layout);
        assert_eq!(pad, [6, 7]);
        let device = json!({
            "info": { "id": "k", "name": "K", "kind": "Keyboard" }, "leds": 8,
            "region": { "x": 0.3, "y": 0.4, "w": 0.4, "h": 0.2 },
        });
        let mut shapes = Shapes::default();
        shapes.layouts.insert("k".into(), layout.clone());
        let whole = placed(&mut shapes, std::slice::from_ref(&device));
        assert!(whole.len() == 1 && whole[0].can_split && !whole[0].split);

        for degrees in [0, 30, 90, 200] {
            let mut row = whole[0].clone();
            turn_to(&mut row, degrees);
            let turn = orientation(&row);
            let before = freergb_core::led_places(&layout, region(&row), turn, None);
            let block = Block {
                leds: pad.iter().map(|i| *i as u16).collect(),
                region: part_of(&row, &layout, &pad),
                orientation: turn,
            };
            let main = part_of(&row, &layout, &rest);
            let after = freergb_core::led_places(&layout, main, turn, Some(&block));
            for (a, b) in before.iter().zip(&after) {
                assert!(
                    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4,
                    "{a:?} {b:?}"
                );
            }

            let mut device = device.clone();
            device["region"] = json!(main);
            device["orientation"] = json!(turn);
            device["block"] = json!(block);
            let rows = placed(&mut shapes, &[device]);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1].id, "block:k");
            assert!(rows.iter().all(|r| r.split && !r.can_split));
            assert_eq!((rows[0].dots.row_count(), rows[1].dots.row_count()), (6, 2));
            assert_eq!((rows[1].columns, rows[1].lines), (2, 2));
            let back = whole_of(&rows[0], &layout, &rest);
            assert!((back.x - row.x).abs() < 1e-4 && (back.w - row.w).abs() < 1e-4);
            assert!((back.y - row.y).abs() < 1e-4 && (back.h - row.h).abs() < 1e-4);
        }
    }

    #[test]
    fn regions_stay_on_the_canvas() {
        for (x, y, w, h) in [
            (-1.0, 2.0, 0.3, 0.3),
            (0.9, 0.9, 0.5, 0.5),
            (0.0, 0.0, 3.0, 0.0),
        ] {
            let r = fit(x, y, w, h);
            assert!(r.is_valid(), "{r:?}");
            assert!(r.x + r.w <= 1.0001 && r.y + r.h <= 1.0001, "{r:?}");
        }
    }

    #[test]
    fn arranging_gives_every_device_its_own_place() {
        let device = |id: &str, kind: &str, leds: u32| {
            json!({
                "info": {"id": id, "name": id, "kind": kind}, "leds": leds, "status": "Connected",
            })
        };
        let places = arranged(
            &json!([
                device("k", "Keyboard", 104),
                device("m", "Mouse", 2),
                device("s", "LightingController", 42),
            ]),
            &HashMap::new(),
        );
        assert_eq!(places.len(), 3);
        for (i, (id, a)) in places.iter().enumerate() {
            assert!(a.is_valid(), "{id} {a:?}");
            for (other, b) in &places[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{id} {a:?} covers {other} {b:?}");
            }
        }
    }

    #[test]
    fn a_motherboard_shows_its_parts_and_its_own_lights() {
        let mut board = json!({
            "info": {"id": "hid:0b05:19af:1", "name": "Board", "usb_vid": 0x0b05, "usb_pid": 0x19af},
            "leds": 13, "status": "Connected",
            "parts": [{"header": 2, "part": 1, "start": 1, "kind": "fan", "name": "Rear", "leds": 12,
                "region": {"x": 0.1, "y": 0.2, "w": 0.2, "h": 0.3}, "orientation": {"rotation": 90}}],
        });
        assert_eq!(place_rows(&board).len(), 1);
        board["onboard"] = json!({"leds": [0], "region": {"x": 0.4, "y": 0.4, "w": 0.2, "h": 0.2}});
        let rows = place_rows(&board);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "part:0b05:19af:2:1");
        assert_eq!((rows[0].x, rows[0].rotation), (0.1, 90));
        assert_eq!(rows[0].dots.row_count(), 12);
        assert!(rows[0].dots.row_data(0).unwrap().x > 0.9, "turned");
        assert_eq!(
            part_params(&rows[0].id),
            Some(json!({"key": "0b05:19af", "header": 2, "part": 1}))
        );
        let own = &rows[1];
        assert_eq!((own.id.as_str(), own.part), ("own:hid:0b05:19af:1", true));
        assert_eq!((own.x, own.dots.row_count()), (0.4, 1));
        assert_eq!(part_params(&own.id), None);
        assert_eq!(device_id(&own.id), "hid:0b05:19af:1");
        let key = own_key(&json!([board]), &own.id);
        assert_eq!(key.as_deref(), Some("0b05:19af"));
        // Arranging moves the parts, not the outline that is drawn around them.
        let places = arranged(&json!([board]), &HashMap::new());
        assert!(places.iter().all(|(id, _)| id != "hid:0b05:19af:1"));
        assert_eq!(places.len(), 2);
    }

    #[test]
    fn clicking_the_lit_rings_tells_their_order() {
        let at = |id: &str, x| DeviceRow {
            id: id.into(),
            x,
            ..DeviceRow::default()
        };
        let rows = [at("a", 0.1), at("b", 0.2), at("c", 0.3)];
        let mut order = Order {
            rings: rows.iter().map(|r| r.id.to_string()).collect(),
            clicked: Vec::new(),
        };
        // The first on the cable hangs where the second was drawn.
        assert!(!order.click("b"));
        assert!(!order.click("b"), "a place is taken only once");
        assert!(!order.click("other"));
        assert!(order.click("c"), "the last place follows by itself");
        let new: Vec<_> = reordered(&rows, &order)
            .iter()
            .map(|(i, place)| (*i, place.x))
            .collect();
        assert_eq!(new, [(0, 0.2), (1, 0.3), (2, 0.1)]);
    }

    #[test]
    fn names_at_the_same_spot_are_listed_below_each_other() {
        let at = |x| DeviceRow {
            x,
            ..DeviceRow::default()
        };
        let model = VecModel::from(vec![at(0.0), at(0.0), at(0.5), at(0.0)]);
        stack_labels(&model);
        let slots: Vec<_> = model.iter().map(|row| row.slot).collect();
        assert_eq!(slots, [0, 1, 0, 2]);
    }

    #[test]
    fn turns_match_what_the_canvas_shows() {
        // Seen from the middle of the device, in heights of the canvas.
        let place = |row: &DeviceRow, x, y| {
            let region = fit(row.x, row.y, row.w, row.h);
            let (x, y) = orientation(row).place(x, y, region);
            let middle = (region.x + region.w / 2.0, region.y + region.h / 2.0);
            ((x - middle.0) * CANVAS_ASPECT, y - middle.1)
        };
        let near = |a: (f32, f32), b: (f32, f32)| {
            assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-4, "{a:?} {b:?}");
        };
        for rotation in (0..360).step_by(15) {
            for flips in 0..4 {
                let mut row = DeviceRow {
                    x: 0.4,
                    y: 0.4,
                    w: 0.2,
                    h: 0.1,
                    flip_x: flips & 1 != 0,
                    flip_y: flips & 2 != 0,
                    ..DeviceRow::default()
                };
                turn_to(&mut row, rotation);
                let (x, y) = place(&row, 0.2, 0.3);
                for (turn, expected) in [
                    (Turn::Clockwise, (-y, x)),
                    (Turn::MirrorX, (-x, y)),
                    (Turn::MirrorY, (x, -y)),
                ] {
                    let mut next = row.clone();
                    turned(&mut next, turn);
                    near(place(&next, 0.2, 0.3), expected);
                }
            }
        }
    }

    #[test]
    fn a_turned_device_takes_its_shape_along() {
        let start = DeviceRow {
            x: 0.4,
            y: 0.45,
            w: 0.2,
            h: 0.1,
            ..DeviceRow::default()
        };
        let mut row = start.clone();
        turn_to(&mut row, 44);
        assert_eq!((row.w, row.h), (0.2, 0.1));
        turn_to(&mut row, 90);
        assert!((row.w * CANVAS_ASPECT - 0.1).abs() < 1e-5 && (row.h - 0.33).abs() < 1e-5);
        turn_to(&mut row, 360);
        assert_eq!(row.rotation, 0);
        assert!((row.w - 0.2).abs() < 1e-5 && (row.x - 0.4).abs() < 1e-5);
        // Nothing to take along when it fills the canvas.
        let mut full = DeviceRow {
            w: 1.0,
            h: 1.0,
            ..DeviceRow::default()
        };
        turn_to(&mut full, 90);
        assert_eq!((full.w, full.h), (1.0, 1.0));
    }

    #[test]
    fn a_ring_only_turns_its_lights() {
        let mut row = DeviceRow {
            ring: true,
            y: 0.7,
            w: 0.2,
            h: 0.3,
            ..DeviceRow::default()
        };
        for degrees in [30, 45, 137] {
            turn_to(&mut row, degrees);
            assert_eq!((row.x, row.y, row.w, row.h), (0.0, 0.7, 0.2, 0.3));
            assert_eq!((row.rotation, tilt(&row)), (degrees, 0));
        }
    }

    #[test]
    fn a_tilted_strip_stays_on_the_canvas() {
        for degrees in 0..360 {
            let mut row = DeviceRow {
                x: 0.02,
                y: 0.95,
                w: 0.9,
                h: 0.05,
                ..DeviceRow::default()
            };
            turn_to(&mut row, degrees);
            let (x, y, w, h) = outer(&row);
            assert!(x > -0.01 && y > -0.01, "{degrees}: {x} {y}");
            assert!(x + w < 1.01 && y + h < 1.01, "{degrees}: {w} {h}");
        }
    }

    #[test]
    fn the_pointer_finds_straight_easily() {
        assert_eq!([88.2, 87.4, -1.0, 271.9].map(snapped), [90, 87, 0, 270]);
    }

    #[test]
    fn faults_are_shown_with_their_message() {
        let row = row(&json!({
            "info": {"id": "a", "name": "A", "vendor": "V", "kind": "Mouse"},
            "status": {"Faulted": "no answer"}, "leds": 2, "brightness": 0.5,
        }));
        assert_eq!(row.fault, "no answer");
        assert_eq!(row.tone, Tone::Danger);
        assert_eq!((row.x, row.w), (0.0, 1.0));
    }

    #[test]
    fn a_working_device_is_known_by_its_setup_key() {
        let card = |phase: &str, configured: bool| json!({"cards": [{"key": "usb:1", "phase": phase, "engine_id": "module:a", "configured": configured}]});
        assert_eq!(ready_key(&card("ready", true), "module:a"), Some("usb:1"));
        assert_eq!(ready_key(&card("ready", true), "module:b"), None);
        assert_eq!(ready_key(&card("ready", false), "module:a"), None);
        assert_eq!(ready_key(&card("failed", true), "module:a"), None);
        assert_eq!(ready_key(&Value::Null, "module:a"), None);
    }

    #[test]
    fn only_supported_cards_can_be_set_up() {
        let card = |module: Value, phase: &str| {
            setup_row(&json!({"key": "k", "name": "n", "phase": phase, "module": module})).unwrap()
        };
        assert!(card(json!("razer-chroma"), "detected").can_start);
        assert!(!card(Value::Null, "unsupported").can_start);
        assert!(card(json!("razer-chroma"), "failed").can_retry);
    }

    #[test]
    fn module_rows_say_only_what_is_not_obvious() {
        let row = |name: &str, vendor: &str, phase: &str| {
            setup_row(&json!({
                "key": "usb:054c:05c4:if0", "name": name, "vendor": vendor, "kind": "Other",
                "phase": phase, "module": "m", "configured": true, "hardware_verified": false,
            }))
            .unwrap()
        };
        let ready = row("Sony DualShock 4", "Sony", "ready");
        assert_eq!((ready.vendor.as_str(), ready.hint.as_str()), ("", ""));
        assert_eq!(ready.kind, "Gamepad");
        let waiting = row("Void Elite", "Corsair", "waiting");
        assert_eq!(waiting.vendor, "Corsair");
    }
}
