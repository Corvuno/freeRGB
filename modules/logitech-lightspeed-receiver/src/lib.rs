// SPDX-License-Identifier: GPL-2.0-or-later
//! Logitech mice behind a Lightspeed receiver or the Powerplay mat, for Windows,
//! ported from OpenRGB's `DetectLogitechLightspeedReceiver` (commit
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac).
//!
//! The assigned interface takes short reports (usage 1): the receiver's own
//! registers, and its list of paired devices. Long reports (usage 2), which
//! carry the colours, are companion port 1. On Linux the daemon hides these
//! receivers, because the kernel presents every mouse behind them.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Companion, Hid, Module};
use freergb_module_api::{
    companion, Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError,
    ModuleInfo, Restore,
};
use freergb_module_logitech_hidpp_mouse::{Device, Lights, DEVICES};

pub const MODULE_ID: &str = "logitech-lightspeed-receiver";
pub const VID: u16 = 0x046D;
pub const INTERFACE: i32 = 2;
pub const PAGE: u16 = 0xFF00;
/// See `companion-policy.json`.
pub const LONG_PORT: u8 = 1;
pub const RECEIVERS: &[(&str, u16)] = &[
    ("Logitech Lightspeed Receiver", 0xC539),
    ("Logitech G Powerplay Mousepad", 0xC53A),
];

const SHORT: u8 = 0x10;
/// The receiver itself.
const RECEIVER: u8 = 0xFF;
const SET_REGISTER: u8 = 0x80;
const GET_REGISTER: u8 = 0x81;
const NOTIFICATIONS: u8 = 0x00;
const CONNECTION: u8 = 0x02;
/// Notification "device connection".
const CONNECTED: u8 = 0x41;
const LINK_OFF: u8 = 0x40;
const ANSWER_TIMEOUT_MS: i32 = 300;
const MAX_OTHER_REPORTS: usize = 16;
/// A Lightspeed receiver has one slot per device; Unifying allows six.
const MAX_PAIRED: u8 = 6;

fn error(code: ErrorCode, message: &str) -> ModuleError {
    ModuleError::new(code, message)
}

/// One register access on the receiver; returns the three data bytes.
fn register(
    hid: &mut dyn Hid,
    access: u8,
    address: u8,
    data: [u8; 3],
) -> Result<[u8; 3], ModuleError> {
    hid.write(&[SHORT, RECEIVER, access, address, data[0], data[1], data[2]])?;
    for _ in 0..MAX_OTHER_REPORTS {
        let r = hid.read(7, ANSWER_TIMEOUT_MS)?;
        if r.is_empty() {
            break;
        }
        if r.len() < 7 || r[1] != RECEIVER {
            continue;
        }
        if r[2..4] == [access, address] {
            return Ok([r[4], r[5], r[6]]);
        }
        if r[2..5] == [0x8F, access, address] {
            return Err(error(ErrorCode::Unsupported, "receiver refused a request"));
        }
    }
    Err(error(ErrorCode::Timeout, "receiver did not answer"))
}

/// `getWirelessDevice`: slot and wireless ID of every paired device that is on.
fn paired(hid: &mut dyn Hid) -> Result<Vec<(u8, u16)>, ModuleError> {
    let flags = register(hid, GET_REGISTER, NOTIFICATIONS, [0; 3])?;
    if flags[1] & 1 == 0 {
        register(hid, SET_REGISTER, NOTIFICATIONS, [0, 1, 0])?;
    }
    let count = register(hid, GET_REGISTER, CONNECTION, [0; 3])?[1];
    if count == 0 || count > MAX_PAIRED {
        return Err(error(
            ErrorCode::Unsupported,
            "no device paired to the receiver",
        ));
    }
    // Ask the receiver to announce its devices again.
    hid.write(&[SHORT, RECEIVER, SET_REGISTER, CONNECTION, 0x02, 0, 0])?;
    let mut found = Vec::new();
    let mut announced = 0;
    for _ in 0..MAX_OTHER_REPORTS {
        let r = hid.read(7, ANSWER_TIMEOUT_MS)?;
        if r.is_empty() || announced == count {
            break;
        }
        if r.len() < 7 || r[1] == RECEIVER || r[2] != CONNECTED {
            continue;
        }
        announced += 1;
        if r[4] & LINK_OFF == 0 {
            found.push((r[1], u16::from_le_bytes([r[5], r[6]])));
        }
    }
    Ok(found)
}

#[derive(Default)]
pub struct Receiver(Vec<Lights>);

impl Receiver {
    fn paint(&self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let mut rest = colors;
        let mut long = Companion::new(hid, LONG_PORT);
        for lights in &self.0 {
            let (own, next) = rest.split_at(lights.len());
            lights.paint(own, &mut long)?;
            rest = next;
        }
        Ok(())
    }

    fn leds(&self) -> usize {
        self.0.iter().map(Lights::len).sum()
    }
}

fn receiver_name(i: &InterfaceInfo) -> Option<&'static str> {
    (i.vid == VID && i.interface == INTERFACE && i.usage_page == PAGE && i.usage == 1)
        .then(|| RECEIVERS.iter().find(|(_, pid)| *pid == i.pid))
        .flatten()
        .map(|(name, _)| *name)
}

impl Module for Receiver {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechController".into(),
            api: companion::API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let name = receiver_name(i);
        Identification {
            supported: name.is_some(),
            model: name.map(Into::into),
            kind: name.map(|_| DeviceKind::Mouse),
            reason: name
                .is_none()
                .then(|| "not the short-report interface of a Lightspeed receiver".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.0.clear();
        if receiver_name(i).is_none() {
            return Err(error(ErrorCode::Unsupported, "not a Lightspeed receiver"));
        }
        // The Powerplay receiver carries the mat and the mouse; both are driven.
        let mut devices: Vec<(&Device, Lights)> = Vec::new();
        let mut failure = None;
        for (slot, wireless_id) in paired(hid)? {
            let Some(d) = DEVICES.iter().find(|d| d.pid == wireless_id) else {
                continue;
            };
            let mut long = Companion::new(hid, LONG_PORT);
            let lights = Lights::discover(&mut long, slot).and_then(|l| {
                l.take_control(&mut long)?;
                Ok(l)
            });
            match lights {
                Ok(l) => devices.push((d, l)),
                Err(e) => failure = Some(e),
            }
        }
        // The mouse names the device, where there is one.
        let Some(main) = devices
            .iter()
            .map(|(d, _)| *d)
            .max_by_key(|d| d.kind == DeviceKind::Mouse)
        else {
            return Err(failure.unwrap_or_else(|| {
                error(
                    ErrorCode::Unsupported,
                    "no supported mouse is switched on at this receiver",
                )
            }));
        };
        let names: Vec<String> = devices
            .iter()
            .flat_map(|(d, l)| {
                let mat = d.kind == DeviceKind::Mousemat;
                l.names()
                    .map(move |n| if mat { format!("Mat {n}") } else { n })
            })
            .collect();
        let mut layout = LedLayout::strip(names.len() as u16);
        layout.leds = names
            .into_iter()
            .zip(layout.leds)
            .map(|(name, led)| Led { name, ..led })
            .collect();
        self.0 = devices.into_iter().map(|(_, l)| l).collect();
        Ok(Capabilities {
            name: main.name.into(),
            kind: main.kind,
            layout,
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.0.is_empty() || colors.len() != self.leds() {
            return Err(error(ErrorCode::Protocol, "invalid frame"));
        }
        self.paint(colors, hid)
    }

    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let Some(c) = color {
            self.paint(&vec![c; self.leds()], hid)?;
        }
        self.0.clear();
        Ok(())
    }
}
