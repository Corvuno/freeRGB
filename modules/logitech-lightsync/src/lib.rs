// SPDX-License-Identifier: GPL-2.0-or-later
//! Wired Logitech mice of the first Lightsync generation: direct colour.
//!
//! They take the short command that stops them saving to flash on one HID
//! collection and colours on another, where they also answer. The colours are on
//! the assigned interface (usage 2), the command goes to companion port 1
//! (usage 1). No colour is sent before the mouse confirmed that command.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Companion, Hid, Module};
use freergb_module_api::{
    companion, Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError,
    ModuleInfo, Restore,
};

pub const MODULE_ID: &str = "logitech-lightsync";
pub const VID: u16 = 0x046D;
pub const INTERFACE: i32 = 1;
pub const PAGE: u16 = 0xFF00;
pub const MAIN_USAGE: u16 = 2;
/// The collection for short commands, see `companion-policy.json`.
pub const COMMAND_PORT: u8 = 1;
pub const COMMAND_USAGE: u16 = 1;

const DEVICE_INDEX: u8 = 0xFF;
const FEATURE: u8 = 0x0E;
/// `SetDirectMode`; upstream: "If direct, disable save to flash".
const DIRECT_FUNCTION: u8 = 0x8A;
const ANSWER_TIMEOUT_MS: i32 = 500;
/// Reports other than the awaited answer that are skipped.
const MAX_OTHER_REPORTS: usize = 32;

#[derive(Debug, PartialEq)]
pub struct Device {
    pub name: &'static str,
    pub pid: u16,
    pub zones: &'static [&'static str],
    /// `fctn_ase_id`: function number and software ID of the colour command.
    pub function: u8,
}

const ONE: &[&str] = &["Logo"];
const TWO: &[&str] = &["DPI", "Logo"];

const fn device(
    name: &'static str,
    pid: u16,
    zones: &'static [&'static str],
    function: u8,
) -> Device {
    Device {
        name,
        pid,
        zones,
        function,
    }
}

pub const DEVICES: &[Device] = &[
    device("Logitech G203 Prodigy", 0xC084, ONE, 0x3A),
    device("Logitech G303 Daedalus Apex", 0xC080, TWO, 0x3A),
    device("Logitech G403 HERO", 0xC08F, TWO, 0x3A),
    device("Logitech G Pro Gaming Mouse", 0xC085, ONE, 0x3C),
    device("Logitech G Pro HERO Gaming Mouse", 0xC08C, ONE, 0x3C),
];

pub fn find(i: &InterfaceInfo) -> Option<&'static Device> {
    (i.vid == VID && i.interface == INTERFACE && i.usage_page == PAGE && i.usage == MAIN_USAGE)
        .then(|| DEVICES.iter().find(|d| d.pid == i.pid))
        .flatten()
}

/// `UpdateMouseLED` with mode "static", which upstream uses for direct colour.
fn color_report(function: u8, zone: u8, c: Rgb) -> [u8; 20] {
    let mut b = [0; 20];
    b[..10].copy_from_slice(&[
        0x11,
        DEVICE_INDEX,
        FEATURE,
        function,
        zone,
        0x01,
        c.r,
        c.g,
        c.b,
        0x02,
    ]);
    b
}

/// Waits for the answer to `function`. Upstream takes the next report, whatever
/// it is; here an error or silence is a failure.
fn await_answer(function: u8, hid: &mut dyn Hid) -> Result<(), ModuleError> {
    for _ in 0..MAX_OTHER_REPORTS {
        let r = hid.read(20, ANSWER_TIMEOUT_MS)?;
        if r.is_empty() {
            break;
        }
        if r.len() < 4 || !matches!(r[0], 0x10 | 0x11) || r[1] != DEVICE_INDEX {
            continue;
        }
        if r[2..4] == [FEATURE, function] {
            return Ok(());
        }
        // HID++ 1.0 and 2.0 error reports repeat the refused request.
        if matches!(r[2], 0x8F | 0xFF) && r.get(3..5) == Some(&[FEATURE, function]) {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                format!("mouse refused command {function:02x}"),
            ));
        }
    }
    Err(ModuleError::new(ErrorCode::Timeout, "mouse did not answer"))
}

#[derive(Default)]
pub struct Lightsync(Option<&'static Device>);

fn paint(d: &Device, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    for (zone, c) in colors.iter().enumerate() {
        hid.write(&color_report(d.function, zone as u8, *c))?;
        await_answer(d.function, hid)?;
    }
    Ok(())
}

impl Module for Lightsync {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechGLightsyncController".into(),
            api: companion::API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let d = find(i);
        Identification {
            supported: d.is_some(),
            model: d.map(|d| d.name.into()),
            kind: d.map(|_| DeviceKind::Mouse),
            reason: d
                .is_none()
                .then(|| "not the colour interface of a supported Logitech mouse".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.0 = None;
        let d = find(i).ok_or_else(|| {
            ModuleError::new(ErrorCode::Unsupported, "not a supported Logitech mouse")
        })?;
        Companion::new(hid, COMMAND_PORT).write(&[
            0x10,
            DEVICE_INDEX,
            FEATURE,
            DIRECT_FUNCTION,
            0x01,
            0x01,
            0x00,
        ])?;
        await_answer(DIRECT_FUNCTION, hid)?;
        self.0 = Some(d);
        let mut layout = LedLayout::strip(d.zones.len() as u16);
        layout.leds = d
            .zones
            .iter()
            .zip(layout.leds)
            .map(|(name, led)| Led {
                name: (*name).into(),
                ..led
            })
            .collect();
        Ok(Capabilities {
            name: d.name.into(),
            kind: DeviceKind::Mouse,
            layout,
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match self.0 {
            Some(d) if d.zones.len() == colors.len() => paint(d, colors, hid),
            _ => Err(ModuleError::new(ErrorCode::Protocol, "invalid frame")),
        }
    }

    /// Direct mode stays on: leaving it would let the mouse save again.
    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(d), Some(c)) = (self.0.take(), color) {
            paint(d, &vec![c; d.zones.len()], hid)?;
        }
        Ok(())
    }
}
