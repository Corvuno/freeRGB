// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair peripheral V2 module.
//!
//! Supports wired mice on both controller paths, two mousemats, and the matrix
//! and linear keyboards in the tables (software devices get a keepalive from the
//! module tick), ported from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac. Everything is
//! simulated only. Headsets, receivers and the rest of the family are not
//! claimed.
pub mod devices_table;
pub mod matrix_layouts;
pub mod protocol;
pub mod session;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "corsair-peripheral-v2";

/// Interval of the module tick. Five seconds gives the keepalive a resolution
/// fine enough to repeat at 30 s; the host accepts 500..=10000 ms.
pub const TICK_MS: u64 = 5_000;

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// The device the module opened and the state the keepalive needs.
#[derive(Debug, Clone)]
struct Active {
    pid: u16,
    leds: usize,
    /// Driven through the software colour path (colour blocks and keepalive).
    software: bool,
    /// Key layout reported by the keyboard: "ANSI", "ISO" or "JIS".
    layout: &'static str,
    write_cmd: u8,
    light_ctrl: u8,
    /// The last colours sent, resent by the keepalive.
    last_frame: Option<Vec<[u8; 3]>>,
    /// Ticks since the last frame was sent.
    ticks_since_frame: u64,
}

#[derive(Default)]
pub struct CorsairPeripheralV2 {
    active: Option<Active>,
}

impl freergb_module_api::sdk::Module for CorsairPeripheralV2 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CorsairPeripheralV2Controller".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        _: Option<&[Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        let pid = session::open(h)?;
        let leds = session::leds_for_pid(u32::from(pid)).ok_or_else(|| err("unknown PID"))?;
        let is_keyboard = session::is_keyboard_pid(pid);
        let write_cmd = session::write_cmd_for(pid);
        let software = session::software_device(pid);
        let light_ctrl = if pid == session::K57_WIRED_PID {
            protocol::LIGHT_CTRL1
        } else if session::NO_PROBE_PIDS.contains(&pid) {
            protocol::LIGHT_CTRL2
        } else {
            session::probe_light_ctrl(h, write_cmd)?
        };
        // Matrix keyboards: the keyboard reports its layout, and that layout
        // decides the LED count (ISO and JIS add keys to ANSI).
        let layout = if session::matrix_layout(pid).is_some() {
            session::keyboard_layout(h, write_cmd)?
        } else {
            "ANSI"
        };
        let leds = session::matrix_layout_named(pid, layout)
            .map(|l| l.led_values.len())
            .unwrap_or(leds);
        session::enter_software_mode(h, write_cmd)?;
        self.active = Some(Active {
            pid,
            leds,
            software: is_keyboard || software.is_some(),
            layout,
            write_cmd,
            light_ctrl,
            last_frame: None,
            ticks_since_frame: 0,
        });

        let (kind, zone_name) = if is_keyboard {
            (DeviceKind::Keyboard, "Keyboard")
        } else if software.is_some_and(|d| d.mousemat) {
            (DeviceKind::Mousemat, "Mousemat")
        } else {
            (DeviceKind::Mouse, "Mouse")
        };
        let name = id.model.unwrap_or_else(|| "Corsair V2 device".into());
        let zone_leds: Vec<Led> = (0..leds)
            .map(|n| Led {
                name: format!("LED {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect();
        Ok(Capabilities {
            name,
            kind,
            layout: LedLayout {
                width: leds as u16,
                height: 1,
                leds: zone_leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: zone_name.into(),
                leds,
            }],
        })
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let a = self
            .active
            .as_mut()
            .ok_or_else(|| err("Corsair V2 module is not initialized"))?;
        let rgb: Vec<[u8; 3]> = colors.iter().map(|c| [c.r, c.g, c.b]).collect();
        if let Some(layout) = session::matrix_layout_named(a.pid, a.layout) {
            session::frame_matrix(h, layout, a.write_cmd, a.light_ctrl, &rgb)?;
        } else if a.software {
            session::frame_software(h, a.leds, a.write_cmd, a.light_ctrl, &rgb)?;
        } else {
            let spec = session::MICE
                .iter()
                .find(|m| m.pid == a.pid)
                .ok_or_else(|| err("mouse not in table"))?;
            session::frame(h, spec, a.write_cmd, a.light_ctrl, &rgb)?;
        }
        a.last_frame = Some(rgb);
        a.ticks_since_frame = 0;
        Ok(())
    }

    /// Keepalive: the last frame is resent once it is 30 s old, as OpenRGB does
    /// (its check is `> 30 s`; this repeat happens at 30 s, never later).
    fn tick_interval_ms(&self) -> Option<u64> {
        match &self.active {
            Some(a) if a.software => Some(TICK_MS),
            _ => None,
        }
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(a) = self.active.as_mut() else {
            return Ok(());
        };
        if !a.software {
            return Ok(());
        }
        a.ticks_since_frame += 1;
        if let Some(last) = a.last_frame.clone() {
            if session::keepalive_due(a.ticks_since_frame * TICK_MS) {
                match session::matrix_layout_named(a.pid, a.layout) {
                    Some(layout) => {
                        session::frame_matrix(h, layout, a.write_cmd, a.light_ctrl, &last)?
                    }
                    None => session::frame_software(h, a.leds, a.write_cmd, a.light_ctrl, &last)?,
                }
                a.ticks_since_frame = 0;
            }
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        // Return the device to hardware mode, as OpenRGB's destructor does.
        if let Some(a) = self.active.take() {
            session::restore_hardware_mode(h, a.write_cmd)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
