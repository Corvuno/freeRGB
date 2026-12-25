// SPDX-License-Identifier: GPL-2.0-or-later
//! Logitech G mice and the Powerplay mat with HID++ 2.0 feature 0x8070: direct
//! colour, ported from OpenRGB's Lightspeed controller (commit
//! bbc77470a7cba56af60989e54ba910d5ac66a3ac).
//!
//! Everything goes over the long-report collection (page 0xFF00, usage 2): by
//! cable, and on Linux through the device the kernel creates for a mouse behind
//! a Lightspeed receiver. Every effect is set in RAM only (persistence 0).
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, MODULE_API,
};

pub const MODULE_ID: &str = "logitech-hidpp-mouse";
pub const VID: u16 = 0x046D;
pub const PAGE: u16 = 0xFF00;
pub const MAIN_USAGE: u16 = 2;

const LONG: u8 = 0x11;
const LONG_LEN: usize = 20;
/// The device itself, not one paired to a receiver.
const DEVICE_INDEX: u8 = 0xFF;
const RGB_PAGE: u16 = 0x8070;
/// Root feature 0, function 0 with software ID 1: look up a feature index.
const GET_FEATURE: u8 = 0x01;
// Function bytes of feature 0x8070, software ID 0 as upstream sends them.
const GET_INFO: u8 = 0x00;
const GET_ZONE_INFO: u8 = 0x10;
const GET_EFFECT_INFO: u8 = 0x20;
const SET_EFFECT: u8 = 0x30;
const SET_SW_CONTROL: u8 = 0x80;
/// Effect ID "fixed colour" (`LOGITECH_DEVICE_LED_ON`).
const EFFECT_FIXED: u16 = 0x0001;
const ANSWER_TIMEOUT_MS: i32 = 500;
/// Reports other than the awaited answer that are skipped.
const MAX_OTHER_REPORTS: usize = 16;
const MAX_ZONES: u8 = 8;
const MAX_EFFECTS: u8 = 32;

#[derive(Debug, PartialEq)]
pub struct Device {
    pub name: &'static str,
    pub pid: u16,
    /// USB interface of the detector; `None` where upstream leaves it open.
    pub interface: Option<i32>,
    pub kind: DeviceKind,
}

const fn mouse(name: &'static str, pid: u16, interface: Option<i32>) -> Device {
    Device {
        name,
        pid,
        interface,
        kind: DeviceKind::Mouse,
    }
}

/// `REGISTER_HID_DETECTOR_*` for `DetectLogitechWired` and, with the IDs the
/// Linux kernel gives to wireless devices, `DetectLogitechWireless`.
pub const DEVICES: &[Device] = &[
    mouse("Logitech G403 Prodigy", 0xC083, Some(1)),
    mouse("Logitech G403 Wireless (wired)", 0xC082, Some(1)),
    mouse("Logitech G502 Proteus Spectrum", 0xC332, Some(1)),
    mouse("Logitech G502 HERO", 0xC08B, Some(1)),
    mouse("Logitech G502 Wireless (wired)", 0xC08D, None),
    mouse("Logitech G703 Wireless (wired)", 0xC087, Some(1)),
    mouse("Logitech G703 HERO Wireless (wired)", 0xC090, None),
    mouse("Logitech G900 Wireless (wired)", 0xC081, Some(1)),
    mouse("Logitech G903 Wireless (wired)", 0xC086, Some(1)),
    mouse("Logitech G903 HERO Wireless (wired)", 0xC091, Some(2)),
    mouse("Logitech G Pro Wireless (wired)", 0xC088, Some(2)),
    mouse("Logitech G403 Wireless", 0x405D, Some(2)),
    mouse("Logitech G502 Wireless", 0x407F, Some(2)),
    mouse("Logitech G703 Wireless", 0x4070, Some(2)),
    mouse("Logitech G703 HERO Wireless", 0x4086, Some(2)),
    mouse("Logitech G900 Wireless", 0x4053, Some(2)),
    mouse("Logitech G903 Wireless", 0x4067, Some(2)),
    mouse("Logitech G903 HERO Wireless", 0x4087, Some(2)),
    mouse("Logitech G Pro Wireless", 0x4079, Some(2)),
    Device {
        name: "Logitech Powerplay Mat",
        pid: 0x405F,
        interface: Some(2),
        kind: DeviceKind::Mousemat,
    },
];

pub fn find(i: &InterfaceInfo) -> Option<&'static Device> {
    if i.vid != VID || i.usage_page != PAGE || i.usage != MAIN_USAGE {
        return None;
    }
    DEVICES
        .iter()
        .find(|d| d.pid == i.pid && d.interface.is_none_or(|n| n == i.interface))
}

fn request(device: u8, feature: u8, function: u8, data: &[u8]) -> [u8; LONG_LEN] {
    let mut b = [0; LONG_LEN];
    b[..4].copy_from_slice(&[LONG, device, feature, function]);
    b[4..4 + data.len()].copy_from_slice(data);
    b
}

/// Sends one request and returns the parameters of its answer. Upstream takes
/// the next report, whatever it is; here an error or silence is a failure.
fn exchange(
    hid: &mut dyn Hid,
    device: u8,
    feature: u8,
    function: u8,
    data: &[u8],
) -> Result<[u8; 16], ModuleError> {
    hid.write(&request(device, feature, function, data))?;
    for _ in 0..MAX_OTHER_REPORTS {
        let r = hid.read(LONG_LEN, ANSWER_TIMEOUT_MS)?;
        if r.is_empty() {
            break;
        }
        if r.len() < 4 || !matches!(r[0], 0x10 | 0x11) || r[1] != device {
            continue;
        }
        if r[2..4] == [feature, function] {
            let mut answer = [0; 16];
            let n = (r.len() - 4).min(16);
            answer[..n].copy_from_slice(&r[4..4 + n]);
            return Ok(answer);
        }
        // HID++ 1.0 and 2.0 error reports repeat the refused request.
        if matches!(r[2], 0x8F | 0xFF) && r.get(3..5) == Some(&[feature, function]) {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                format!("device refused command {function:02x}"),
            ));
        }
    }
    Err(ModuleError::new(
        ErrorCode::Timeout,
        "device did not answer (a wireless mouse may be asleep)",
    ))
}

/// The lights of one device: who it is on the wire and what it has.
#[derive(Debug, Clone)]
pub struct Lights {
    device: u8,
    feature: u8,
    zones: Vec<Zone>,
}

#[derive(Debug, Clone, Copy)]
struct Zone {
    index: u8,
    location: u16,
    /// Position of the fixed-colour effect in this zone's effect list.
    effect: u8,
}

fn zone_name(location: u16) -> String {
    match location {
        1 => "Primary".into(),
        2 => "Logo".into(),
        3 => "Left".into(),
        4 => "Right".into(),
        5 => "Combined".into(),
        n => format!("Zone {n}"),
    }
}

fn unsupported(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Unsupported, message)
}

impl Lights {
    /// `getFeatureIndex` and `getRGBconfig`: reads only. `device` is 0xFF for
    /// the device itself, or its slot on a receiver.
    pub fn discover(hid: &mut dyn Hid, device: u8) -> Result<Self, ModuleError> {
        let [high, low] = RGB_PAGE.to_be_bytes();
        let feature = exchange(hid, device, 0, GET_FEATURE, &[high, low])?[0];
        if feature == 0 {
            return Err(unsupported("device has no colour feature 0x8070"));
        }
        let count = exchange(hid, device, feature, GET_INFO, &[])?[0];
        if count == 0 || count > MAX_ZONES {
            return Err(unsupported("implausible number of light zones"));
        }
        let mut zones = Vec::new();
        for zone in 0..count {
            let info = exchange(hid, device, feature, GET_ZONE_INFO, &[zone])?;
            let effects = info[3];
            if info[0] != zone || effects > MAX_EFFECTS {
                return Err(unsupported("implausible light zone"));
            }
            let mut fixed = None;
            for effect in 0..effects {
                let e = exchange(hid, device, feature, GET_EFFECT_INFO, &[zone, effect])?;
                if u16::from_be_bytes([e[2], e[3]]) == EFFECT_FIXED {
                    fixed.get_or_insert(effect);
                }
            }
            zones.push(Zone {
                index: zone,
                location: u16::from_be_bytes([info[1], info[2]]),
                effect: fixed.ok_or_else(|| unsupported("a light zone has no fixed colour"))?,
            });
        }
        Ok(Self {
            device,
            feature,
            zones,
        })
    }

    /// `setDirectMode(true)`: software controls the lights from here on.
    pub fn take_control(&self, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        exchange(hid, self.device, self.feature, SET_SW_CONTROL, &[1, 1]).map(|_| ())
    }

    pub fn len(&self) -> usize {
        self.zones.len()
    }

    pub fn is_empty(&self) -> bool {
        self.zones.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.zones.iter().map(|z| zone_name(z.location))
    }

    /// `setMode` for the fixed colour. Byte 12 of the data stays 0: RAM only.
    pub fn paint(&self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        for (z, c) in self.zones.iter().zip(colors) {
            let data = [z.index, z.effect, c.r, c.g, c.b];
            exchange(hid, self.device, self.feature, SET_EFFECT, &data)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct LogitechMouse(Option<Lights>);

impl Module for LogitechMouse {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let d = find(i);
        Identification {
            supported: d.is_some(),
            model: d.map(|d| d.name.into()),
            kind: d.map(|d| d.kind),
            reason: d
                .is_none()
                .then(|| "not the long-report interface of a supported Logitech mouse".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.0 = None;
        let d = find(i).ok_or_else(|| unsupported("not a supported Logitech mouse"))?;
        let lights = Lights::discover(hid, DEVICE_INDEX)?;
        lights.take_control(hid)?;
        let mut layout = LedLayout::strip(lights.len() as u16);
        layout.leds = lights
            .names()
            .zip(layout.leds)
            .map(|(name, led)| Led { name, ..led })
            .collect();
        self.0 = Some(lights);
        Ok(Capabilities {
            name: d.name.into(),
            kind: d.kind,
            layout,
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match &self.0 {
            Some(l) if l.len() == colors.len() => l.paint(colors, hid),
            _ => Err(ModuleError::new(ErrorCode::Protocol, "invalid frame")),
        }
    }

    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(l), Some(c)) = (self.0.take(), color) {
            l.paint(&vec![c; l.len()], hid)?;
        }
        Ok(())
    }
}
