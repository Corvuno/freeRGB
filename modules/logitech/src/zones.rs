// SPDX-License-Identifier: GPL-2.0-or-later
//! Mice and headsets whose lighting is HID++ 2.0 feature 0x8070 (ColorLedEffects):
//! one colour per zone, set as a static effect that is not stored.
//!
//! Port of OpenRGB's `logitech_device` (`LogitechProtocolCommon.cpp`) and
//! `LogitechGLightsyncController`. Both send the same two commands; feature index,
//! zones and effect numbers are asked from the device instead of assumed.
use crate::devices_table::DETECTORS;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, InterfaceInfo, ModuleError, Restore, Zone,
};

pub const TICK_MS: u64 = 1000;
const VID: u16 = 0x046D;
/// Marks our requests, so answers to other programs are not taken for ours.
const SOFTWARE_ID: u8 = 0x07;
const DIRECT_INDEX: u8 = 0xFF;
const RECEIVER_SLOTS: std::ops::RangeInclusive<u8> = 1..=6;
/// Rounds over the receiver's slots, so moving the mouse during setup is enough.
const SEARCH_ROUNDS: usize = 4;

const FEATURE_NAME: u16 = 0x0005;
const FEATURE_WIRELESS_STATUS: u16 = 0x1D4B;
const FEATURE_COLOR_LEDS: u16 = 0x8070;
/// Per-key keyboards expose this next to 0x8070 and must not be claimed this way.
const FEATURE_PER_KEY: u16 = 0x8080;

const GET_INFO: u8 = 0x00;
const GET_ZONE: u8 = 0x10;
const GET_EFFECT: u8 = 0x20;
const SET_EFFECT: u8 = 0x30;
const SET_SOFTWARE_CONTROL: u8 = 0x80;
const EFFECT_STATIC: u16 = 0x0001;
const BUSY: u8 = 0x08;

const LOCATIONS: [&str; 12] = [
    "Unknown",
    "Primary",
    "Logo",
    "Left",
    "Right",
    "Combined",
    "Group One",
    "Group Two",
    "Group Three",
    "Group Four",
    "Group Five",
    "Group Six",
];

/// The HID collection that carries long reports, from `LogitechControllerDetect.cpp`.
pub struct Port {
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: u16,
    pub usage: u16,
    pub kind: DeviceKind,
    pub receiver: bool,
}

const fn mouse(pid: u16, interface: Option<i32>) -> Port {
    Port {
        pid,
        interface,
        usage_page: 0xFF00,
        usage: 2,
        kind: DeviceKind::Mouse,
        receiver: false,
    }
}

const fn receiver(pid: u16) -> Port {
    Port {
        receiver: true,
        ..mouse(pid, Some(2))
    }
}

const fn headset(pid: u16) -> Port {
    Port {
        pid,
        interface: Some(3),
        usage_page: 0xFF43,
        usage: 514,
        kind: DeviceKind::Headset,
        receiver: false,
    }
}

pub const PORTS: &[Port] = &[
    receiver(0xC539),
    receiver(0xC53A),
    mouse(0xC080, Some(1)),
    mouse(0xC081, Some(1)),
    mouse(0xC082, Some(1)),
    mouse(0xC083, Some(1)),
    mouse(0xC084, Some(1)),
    mouse(0xC085, Some(1)),
    mouse(0xC086, Some(1)),
    mouse(0xC087, Some(1)),
    mouse(0xC088, Some(2)),
    mouse(0xC08B, Some(1)),
    mouse(0xC08C, Some(1)),
    mouse(0xC08D, None),
    mouse(0xC08F, Some(1)),
    mouse(0xC090, None),
    mouse(0xC091, Some(2)),
    mouse(0xC332, Some(1)),
    headset(0x0A5C),
    headset(0x0A87),
    headset(0x0A89),
    headset(0x0AB5),
    headset(0x0AFE),
    headset(0x0B1F),
];

/// A product of this family, on any of its interfaces.
pub fn known(vid: u16, pid: u16) -> bool {
    vid == VID && PORTS.iter().any(|p| p.pid == pid)
}

pub fn port(i: &InterfaceInfo) -> Option<&'static Port> {
    PORTS.iter().find(|p| {
        i.vid == VID
            && i.pid == p.pid
            && p.interface.is_none_or(|n| n == i.interface)
            && i.usage_page == p.usage_page
            && i.usage == p.usage
    })
}

fn fail(code: ErrorCode, message: impl Into<String>) -> ModuleError {
    ModuleError::new(code, message)
}

fn asleep() -> ModuleError {
    fail(
        ErrorCode::Timeout,
        "the device does not answer; switch it on, move it, then retry",
    )
}

#[derive(Clone, Copy)]
struct Patience {
    attempts: usize,
    /// Waiting time per attempt, in reads of 10 ms.
    reads: usize,
}
const PROBE: Patience = Patience {
    attempts: 1,
    reads: 10,
};
const SETUP: Patience = Patience {
    attempts: 3,
    reads: 20,
};
const FRAME: Patience = Patience {
    attempts: 2,
    reads: 8,
};

enum Answer {
    Data([u8; 16]),
    Refused,
    /// Asleep, switched off, out of range or not paired.
    Silent,
}

enum Report {
    Answer(Answer),
    Busy,
    Other,
    Nothing,
}

#[derive(Default)]
struct Link {
    index: u8,
    leds: u8,
    wireless_status: u8,
    /// Another program set the lighting, or the wireless device came back and has
    /// forgotten ours.
    lost: bool,
}

impl Link {
    fn read(
        &mut self,
        h: &mut dyn Hid,
        wanted: Option<(u8, u8)>,
        timeout_ms: i32,
    ) -> Result<Report, ModuleError> {
        let r = h.read(64, timeout_ms)?;
        if r.is_empty() {
            return Ok(Report::Nothing);
        }
        if r.len() < 6 || !matches!(r[0], 0x10 | 0x11) || r[1] != self.index {
            return Ok(Report::Other);
        }
        // HID++ 2.0 error (0xFF) and the receiver's HID++ 1.0 error (0x8F).
        if matches!(r[2], 0xFF | 0x8F) {
            return Ok(match (wanted == Some((r[3], r[4])), r[2], r[5]) {
                (false, ..) => Report::Other,
                (true, 0x8F, _) => Report::Answer(Answer::Silent),
                (true, _, BUSY) => Report::Busy,
                (true, ..) => Report::Answer(Answer::Refused),
            });
        }
        if wanted == Some((r[2], r[3])) {
            let mut data = [0; 16];
            let n = (r.len() - 4).min(16);
            data[..n].copy_from_slice(&r[4..4 + n]);
            return Ok(Report::Answer(Answer::Data(data)));
        }
        let (function, sender) = (r[3] & 0xF0, r[3] & 0x0F);
        self.lost |= match sender {
            SOFTWARE_ID => false,
            0 => self.wireless_status != 0 && r[2] == self.wireless_status && function == 0,
            // Answers to other programs reach us too.
            _ => {
                self.leds != 0
                    && r[2] == self.leds
                    && matches!(function, SET_EFFECT | SET_SOFTWARE_CONTROL)
            }
        };
        Ok(Report::Other)
    }

    fn drain(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        for _ in 0..32 {
            if let Report::Nothing = self.read(h, None, 0)? {
                break;
            }
        }
        Ok(())
    }

    /// `Err` only when the USB handle itself fails; a silent device is an answer.
    fn request(
        &mut self,
        h: &mut dyn Hid,
        feature: u8,
        function: u8,
        data: &[u8],
        patience: Patience,
    ) -> Result<Answer, ModuleError> {
        self.drain(h)?;
        let function = function | SOFTWARE_ID;
        let mut report = [0; 20];
        report[..4].copy_from_slice(&[0x11, self.index, feature, function]);
        report[4..4 + data.len()].copy_from_slice(data);
        for _ in 0..patience.attempts {
            h.write(&report)?;
            let mut quiet = 0;
            for _ in 0..patience.reads + 64 {
                match self.read(h, Some((feature, function)), 10)? {
                    Report::Answer(answer) => return Ok(answer),
                    Report::Busy => {
                        h.delay_ms(10)?;
                        break;
                    }
                    Report::Other => {}
                    Report::Nothing => {
                        quiet += 1;
                        if quiet >= patience.reads {
                            break;
                        }
                    }
                }
            }
        }
        Ok(Answer::Silent)
    }

    /// During setup every answer is needed.
    fn ask(
        &mut self,
        h: &mut dyn Hid,
        feature: u8,
        function: u8,
        data: &[u8],
    ) -> Result<[u8; 16], ModuleError> {
        match self.request(h, feature, function, data, SETUP)? {
            Answer::Data(d) => Ok(d),
            Answer::Refused => Err(fail(
                ErrorCode::Protocol,
                "the device refused a lighting question",
            )),
            Answer::Silent => Err(asleep()),
        }
    }

    /// `Root.GetFeature`: index of a feature, `Some(0)` when absent, `None` if silent.
    fn feature(
        &mut self,
        h: &mut dyn Hid,
        page: u16,
        patience: Patience,
    ) -> Result<Option<u8>, ModuleError> {
        Ok(
            match self.request(h, 0, 0, &page.to_be_bytes(), patience)? {
                Answer::Data(d) => Some(d[0]),
                Answer::Refused => Some(0),
                Answer::Silent => None,
            },
        )
    }

    fn name(&mut self, h: &mut dyn Hid) -> Result<Option<String>, ModuleError> {
        let index = self.feature(h, FEATURE_NAME, SETUP)?.ok_or_else(asleep)?;
        if index == 0 {
            return Ok(None);
        }
        let length = usize::from(self.ask(h, index, 0x00, &[])?[0]).min(64);
        let mut name = Vec::new();
        while name.len() < length {
            let part = self.ask(h, index, 0x10, &[name.len() as u8])?;
            name.extend_from_slice(&part[..(length - name.len()).min(16)]);
        }
        let name = String::from_utf8_lossy(&name);
        let name = name.trim_end_matches('\0').trim();
        Ok((!name.is_empty()).then(|| name.to_owned()))
    }
}

struct Light {
    /// Number of the static effect in this zone; it differs per device.
    effect: u8,
    name: String,
}

pub struct Zones {
    link: Link,
    lights: Vec<Light>,
    claimed: bool,
    wanted: Option<Vec<Rgb>>,
    sent: Vec<Option<Rgb>>,
}

impl Zones {
    pub fn open(
        port: &Port,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<(Self, Capabilities), ModuleError> {
        let mut link = find(port, h)?;
        if link.leds == 0
            || link
                .feature(h, FEATURE_PER_KEY, SETUP)?
                .ok_or_else(asleep)?
                != 0
        {
            return Err(fail(
                ErrorCode::Unsupported,
                "this device does not have the expected zone lighting",
            ));
        }
        link.wireless_status = link
            .feature(h, FEATURE_WIRELESS_STATUS, SETUP)?
            .ok_or_else(asleep)?;
        let name = link.name(h)?.map(|n| format!("Logitech {n}"));
        let lights = lights(&mut link, h)?;
        let listed = || {
            DETECTORS
                .iter()
                .find(|d| d.vid == i.vid && d.pid == i.pid)
                .map_or("Logitech", |d| d.name)
                .to_owned()
        };
        let capabilities = Capabilities {
            name: name.unwrap_or_else(listed),
            kind: port.kind,
            layout: LedLayout {
                width: lights.len() as u16,
                height: 1,
                leds: lights
                    .iter()
                    .enumerate()
                    .map(|(n, light)| Led {
                        name: light.name.clone(),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::Firmware,
            zones: vec![Zone {
                name: "Logitech".into(),
                leds: lights.len(),
            }],
        };
        let zones = Self {
            sent: vec![None; lights.len()],
            link,
            lights,
            claimed: false,
            wanted: None,
        };
        Ok((zones, capabilities))
    }

    fn accepted(
        &mut self,
        h: &mut dyn Hid,
        function: u8,
        data: &[u8],
    ) -> Result<bool, ModuleError> {
        let feature = self.link.leds;
        match self.link.request(h, feature, function, data, FRAME)? {
            Answer::Data(_) => Ok(true),
            Answer::Silent => Ok(false),
            Answer::Refused => Err(fail(
                ErrorCode::Protocol,
                "the device refused a lighting command",
            )),
        }
    }

    /// Claims the lighting if needed and writes changed zones.
    fn paint(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(colors) = self.wanted.clone() else {
            return Ok(());
        };
        if !self.claimed {
            self.sent.fill(None);
            self.link.lost = false;
            self.claimed = self.accepted(h, SET_SOFTWARE_CONTROL, &[1, 1])?;
        }
        for (n, color) in colors.into_iter().enumerate() {
            if !self.claimed {
                break;
            }
            if self.sent[n] == Some(color) {
                continue;
            }
            // The last byte, persistence, stays 0: nothing is stored.
            let data = [n as u8, self.lights[n].effect, color.r, color.g, color.b, 2];
            self.claimed = self.accepted(h, SET_EFFECT, &data)?;
            self.sent[n] = self.claimed.then_some(color);
        }
        Ok(())
    }

    pub fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if colors.len() != self.lights.len() {
            return Err(fail(ErrorCode::Protocol, "invalid Logitech frame"));
        }
        let first = self.wanted.replace(colors.to_vec()).is_none();
        self.link.drain(h)?;
        if self.link.lost {
            self.sent.fill(None);
        }
        // After a lost link the tick decides when the device is back, so one that
        // is switched off does not cost every frame a timeout.
        if self.claimed || first {
            self.paint(h)?;
        }
        Ok(())
    }

    /// Takes the lighting back, at most once per tick, and finds a device that was
    /// asleep or out of range.
    pub fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.wanted.is_none() {
            return Ok(());
        }
        self.link.drain(h)?;
        if self.claimed && !self.link.lost {
            return Ok(());
        }
        self.claimed = false;
        match self.link.feature(h, FEATURE_COLOR_LEDS, PROBE)? {
            Some(_) => self.paint(h),
            None => Ok(()),
        }
    }

    /// Hands the lighting back to the device.
    pub fn release(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.wanted.is_some() {
            self.accepted(h, SET_SOFTWARE_CONTROL, &[0, 0])?;
        }
        Ok(())
    }
}

/// The device itself, or the first one behind the receiver that has zone lighting.
fn find(port: &Port, h: &mut dyn Hid) -> Result<Link, ModuleError> {
    let slots = if port.receiver {
        RECEIVER_SLOTS
    } else {
        DIRECT_INDEX..=DIRECT_INDEX
    };
    let mut dark = None;
    for _ in 0..SEARCH_ROUNDS {
        for index in slots.clone() {
            let mut link = Link {
                index,
                ..Default::default()
            };
            match link.feature(h, FEATURE_COLOR_LEDS, PROBE)? {
                Some(0) => dark = Some(link),
                Some(leds) => {
                    link.leds = leds;
                    return Ok(link);
                }
                None => {}
            }
        }
    }
    dark.ok_or_else(asleep)
}

fn lights(link: &mut Link, h: &mut dyn Hid) -> Result<Vec<Light>, ModuleError> {
    let feature = link.leds;
    let count = link.ask(h, feature, GET_INFO, &[])?[0];
    if !(1..=16).contains(&count) {
        return Err(fail(
            ErrorCode::Unsupported,
            format!("the device reports {count} lighting zones"),
        ));
    }
    let mut lights = Vec::new();
    for zone in 0..count {
        let info = link.ask(h, feature, GET_ZONE, &[zone])?;
        let location = usize::from(u16::from_be_bytes([info[1], info[2]]));
        let mut effect = None;
        for n in 0..info[3].min(32) {
            let d = link.ask(h, feature, GET_EFFECT, &[zone, n])?;
            if u16::from_be_bytes([d[2], d[3]]) == EFFECT_STATIC {
                effect = Some(n);
                break;
            }
        }
        lights.push(Light {
            effect: effect.ok_or_else(|| {
                fail(
                    ErrorCode::Unsupported,
                    format!("lighting zone {} has no fixed colour", zone + 1),
                )
            })?,
            name: match LOCATIONS.get(location) {
                Some(name) if location != 0 => (*name).into(),
                _ => format!("Zone {}", zone + 1),
            },
        });
    }
    Ok(lights)
}
