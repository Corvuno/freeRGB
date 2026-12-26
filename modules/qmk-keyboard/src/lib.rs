// SPDX-License-Identifier: GPL-2.0-or-later
//! Keyboards with QMK firmware: Keychron and VialRGB.
//!
//! Ported from OpenRGB's `QMKController`. The keyboard itself reports its
//! lights, their place in the key matrix and the key codes. See PROVENANCE.md.
mod hsv;
mod keychron;
pub mod tables;
mod vial;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use std::collections::BTreeMap;
use tables::{KEYCHRON, KEY_NAMES};

pub const MODULE_ID: &str = "qmk-keyboard";
const KEYCHRON_VID: u16 = 0x3434;
const VIAL: [(u16, u16, &str); 2] = [
    (0x2E8A, 0x0011, "Raspberry Pi 500+"),
    (0x20A0, 0x422D, "YMDK 84"),
];
const USAGE_PAGE: u16 = 0xFF60;
const USAGE: u16 = 0x61;

const MSG_LEN: usize = 32;
const READ_TIMEOUT_MS: i32 = 500;
const LEDS_PER_REPORT: usize = 9;
/// The host allows 512 HID calls for each request. A Keychron needs two for
/// each key name after about 80 others, a Vial keyboard four.
const MAX_NAMED_LEDS: usize = 210;
/// Keychron numbers its lights in one byte; Vial keyboards of this list have
/// far fewer.
const MAX_LEDS: u16 = 240;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    row: u8,
    col: u8,
    /// QMK keycode of the first layer, 0 if unknown.
    code: u16,
}

struct Keys {
    /// For each light; `None` for lights without a key.
    keys: Vec<Option<Key>>,
    firmware: Option<String>,
}

#[derive(Clone, Copy)]
enum Protocol {
    Vial,
    /// Index into the matrix corrections.
    Keychron(usize),
}

fn find(vid: u16, pid: u16) -> Option<(&'static str, Protocol)> {
    if vid == KEYCHRON_VID {
        let at = KEYCHRON.binary_search_by_key(&pid, |d| d.0).ok()?;
        return Some((KEYCHRON[at].1, Protocol::Keychron(KEYCHRON[at].2)));
    }
    let device = VIAL.iter().find(|d| (d.0, d.1) == (vid, pid))?;
    Some((device.2, Protocol::Vial))
}

pub fn list_devices() -> Vec<serde_json::Value> {
    let keychron = KEYCHRON.iter().map(|d| (KEYCHRON_VID, d.0, d.1));
    keychron
        .chain(VIAL)
        .map(|(vid, pid, name)| {
            serde_json::json!({
                "name": name, "kind": DeviceKind::Keyboard, "vid": vid, "pid": pid,
                "usage_page": USAGE_PAGE, "usage": USAGE,
            })
        })
        .collect()
}

fn error(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn unsupported(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Unsupported, message)
}

fn check_count(count: u16) -> Result<(), ModuleError> {
    if count == 0 || count > MAX_LEDS {
        return Err(error("the keyboard reports an impossible number of lights"));
    }
    Ok(())
}

/// Sends a command and reads the answer, which repeats the first `echo` bytes.
/// `None` if the keyboard does not know the command.
fn try_ask(hid: &mut dyn Hid, command: &[u8], echo: usize) -> Result<Option<Vec<u8>>, ModuleError> {
    let mut report = [0; MSG_LEN + 1];
    report[1..1 + command.len()].copy_from_slice(command);
    hid.write(&report)?;
    let reply = hid.read(MSG_LEN, READ_TIMEOUT_MS)?;
    if reply.len() != MSG_LEN {
        return Err(error("the keyboard does not answer"));
    }
    Ok((reply[..echo] == command[..echo]).then_some(reply))
}

fn ask(hid: &mut dyn Hid, command: &[u8], echo: usize) -> Result<Vec<u8>, ModuleError> {
    try_ask(hid, command, echo)?.ok_or_else(|| error("the keyboard refused a command"))
}

/// How the number of the first light is sent.
#[derive(Clone, Copy)]
enum Order {
    Byte,
    Word,
}

fn colors_per_report(
    colors: &[Rgb],
    command: &[u8],
    order: Order,
    hid: &mut dyn Hid,
) -> Result<(), ModuleError> {
    for (n, part) in colors.chunks(LEDS_PER_REPORT).enumerate() {
        let [lo, hi] = ((n * LEDS_PER_REPORT) as u16).to_le_bytes();
        let mut data = command.to_vec();
        data.push(lo);
        if let Order::Word = order {
            data.push(hi);
        }
        data.push(part.len() as u8);
        data.extend(part.iter().flat_map(|c| hsv::from_rgb(*c)));
        ask(hid, &data, 0)?;
    }
    Ok(())
}

/// The key matrix as a grid; lights without a key go below it.
fn layout(keys: &[Option<Key>]) -> LedLayout {
    let width = keys.iter().flatten().map(|k| u16::from(k.col) + 1).max();
    let width = width.unwrap_or(LEDS_PER_REPORT as u16);
    let rows = keys.iter().flatten().map(|k| u16::from(k.row) + 1).max();
    let rows = rows.unwrap_or(0);
    let mut loose = 0;
    let mut seen = BTreeMap::new();
    let leds: Vec<Led> = keys
        .iter()
        .enumerate()
        .map(|(n, key)| {
            let pos = key.map_or_else(
                || {
                    loose += 1;
                    ((loose - 1) % width, rows + (loose - 1) / width)
                },
                |k| (k.col.into(), k.row.into()),
            );
            let known = key
                .and_then(|k| KEY_NAMES.binary_search_by_key(&k.code, |e| e.0).ok())
                .map(|at| KEY_NAMES[at].1)
                .filter(|name| !name.is_empty());
            let mut name = known.map_or_else(|| format!("LED {}", n + 1), str::to_owned);
            let count = seen.entry(name.clone()).or_insert(0);
            *count += 1;
            if *count > 1 {
                name = format!("{name} ({count})");
            }
            Led { name, pos }
        })
        .collect();
    LedLayout {
        width,
        height: leds.iter().map(|l| l.pos.1 + 1).max().unwrap_or(1),
        leds,
    }
}

#[derive(Default)]
pub struct QmkKeyboard {
    /// Protocol and number of lights after initialize.
    open: Option<(Protocol, usize)>,
}

impl QmkKeyboard {
    fn show(&self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match self.open {
            Some((_, leds)) if colors.len() != leds => Err(error("wrong frame size")),
            Some((Protocol::Vial, _)) => vial::show(colors, hid),
            Some((Protocol::Keychron(_), _)) => keychron::show(colors, hid),
            None => Err(error("not initialized")),
        }
    }
}

impl Module for QmkKeyboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "QMKController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let model = find(i.vid, i.pid).map(|d| d.0);
        let supported = model.is_some() && i.usage_page == USAGE_PAGE && i.usage == USAGE;
        Identification {
            supported,
            model: model.map(Into::into),
            kind: model.map(|_| DeviceKind::Keyboard),
            reason: (!supported).then(|| "not the control interface of a known keyboard".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let (name, protocol) = find(i.vid, i.pid)
            .filter(|_| self.identify(i).supported)
            .ok_or_else(|| unsupported("unsupported device"))?;
        let found = match protocol {
            Protocol::Vial => vial::open(hid)?,
            Protocol::Keychron(patch) => keychron::open(patch, hid)?,
        };
        match protocol {
            Protocol::Vial => vial::direct(hid)?,
            Protocol::Keychron(_) => keychron::direct(hid)?,
        }
        self.open = Some((protocol, found.keys.len()));
        Ok(Capabilities {
            name: name.into(),
            kind: DeviceKind::Keyboard,
            layout: layout(&found.keys),
            firmware: found.firmware,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Keyboard".into(),
                leds: found.keys.len(),
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        self.show(colors, hid)
    }

    /// Nothing is saved; the stored effect returns after a power cycle.
    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(color), Some((_, leds))) = (color, self.open) {
            self.show(&vec![color; leds], hid)?;
        }
        self.open = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
