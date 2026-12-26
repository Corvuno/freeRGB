// SPDX-License-Identifier: GPL-2.0-or-later
//! Roccat Vulcan, Magma and Pyro and Turtle Beach Vulcan II keyboards: direct
//! per-key colour. Control reports go to the assigned interface, frames to the
//! LED interface of the same keyboard (companion port 1).
//!
//! The effect modes are not ported: upstream marks them as saved by the device.
pub mod devices;
pub mod layouts_table;
pub mod report;

use devices::Device;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Companion, Hid, Module};
use freergb_module_api::{
    companion, Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError,
    ModuleInfo, Restore,
};
use layouts_table::Layout;

pub const MODULE_ID: &str = "roccat-vulcan";
/// The LED interface, see `companion-policy.json`.
pub const LED_PORT: u8 = 1;

/// Upstream asks 100 times at 25 ms. A module may wait one second per request,
/// and initialization waits twice.
const READY_TRIES: usize = 19;
const READY_STEP_MS: u64 = 25;
/// Upstream drains until nothing is left; bounded here.
const MAX_DRAIN: usize = 32;

struct Active {
    device: &'static Device,
    version: (u8, u8),
    layout: &'static Layout,
}

#[derive(Default)]
pub struct RoccatVulcan(Option<Active>);

/// Keys for the layout number the keyboard reports, as upstream's `SetupZones`:
/// German, British and French share the ISO table. Where upstream has no table
/// for that number, the keyboard gets its US table or else its only one.
pub fn layout(d: &Device, reported: Option<u8>) -> Option<&'static Layout> {
    let wanted = match reported {
        _ if d.has_light_bar() => 0,
        Some(1..=3) => 2,
        Some(6) => 6,
        _ => 0,
    };
    let (_, known) = layouts_table::DEVICES.iter().find(|x| x.0 == d.pid)?;
    let entry = known
        .iter()
        .find(|x| x.0 == wanted)
        .or_else(|| known.iter().find(|x| x.0 == 0))
        .or_else(|| known.first())?;
    layouts_table::LAYOUTS.get(entry.1)
}

fn wait_until_ready(d: &Device, hid: &mut dyn Hid) -> Result<(), ModuleError> {
    for i in 0..READY_TRIES {
        if i != 0 {
            hid.delay_ms(READY_STEP_MS)?;
        }
        if hid.get_feature(&[0x04], d.ready_len)?.get(1) == Some(&1) {
            return Ok(());
        }
    }
    Err(ModuleError::new(
        ErrorCode::Timeout,
        "keyboard did not report ready",
    ))
}

fn paint(a: &Active, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let keys = a
        .layout
        .keys
        .iter()
        .map(|k| k.0)
        .zip(colors.iter().copied());
    let mut led = Companion::new(hid, LED_PORT);
    for packet in report::frame(a.device, a.version, keys) {
        led.write(&packet)?;
    }
    for _ in 0..MAX_DRAIN {
        if led.read(65, 0)?.is_empty() {
            break;
        }
    }
    led.read(65, 20)?;
    Ok(())
}

impl Module for RoccatVulcan {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "RoccatVulcanKeyboardController".into(),
            api: companion::API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let d = devices::find(i);
        Identification {
            supported: d.is_some(),
            model: d.map(|d| d.name.into()),
            kind: d.map(|_| DeviceKind::Keyboard),
            reason: d
                .is_none()
                .then(|| "not the control interface of a Vulcan family keyboard".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.0 = None;
        let device = devices::find(i).ok_or_else(|| {
            ModuleError::new(ErrorCode::Unsupported, "not a Vulcan family keyboard")
        })?;
        let (id, len) = if device.new_reports {
            (0x09, 9)
        } else {
            (0x0F, 8)
        };
        // Read twice like upstream: the first tells how much is reported, the
        // second is the one evaluated.
        let available = hid.get_feature(&[id], len)?.len();
        let info = hid.get_feature(&[id], len)?;
        let byte = |n: usize| info.get(n).copied().unwrap_or(0);
        let version = (byte(2) / 100, byte(2) % 100);
        let layout = layout(device, (available >= 7).then(|| byte(6)))
            .ok_or_else(|| ModuleError::new(ErrorCode::Internal, "no key table"))?;

        hid.send_feature(&report::direct_mode(device))?;
        wait_until_ready(device, hid)?;
        hid.send_feature(report::enable_direct(device))?;
        wait_until_ready(device, hid)?;

        self.0 = Some(Active {
            device,
            version,
            layout,
        });
        Ok(Capabilities {
            name: device.name.into(),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: layout.width,
                height: layout.height,
                leds: layout
                    .keys
                    .iter()
                    .map(|k| Led {
                        name: k.3.into(),
                        pos: (k.1.into(), k.2.into()),
                    })
                    .collect(),
            },
            firmware: Some(format!("{}.{:02}", version.0, version.1)),
            restore: Restore::LastFrame,
            zones: vec![],
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        match &self.0 {
            Some(a) if a.layout.keys.len() == colors.len() => paint(a, colors, hid),
            _ => Err(ModuleError::new(ErrorCode::Protocol, "invalid frame")),
        }
    }

    fn shutdown(&mut self, color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(a), Some(c)) = (self.0.take(), color) {
            paint(&a, &vec![c; a.layout.keys.len()], hid)?;
        }
        Ok(())
    }
}
