// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair peripheral V2 module.
//!
//! Supports wired mice on both controller paths, two mousemats, and the matrix
//! and linear keyboards in the tables (software devices get a keepalive from the
//! module tick), the Slipstream receivers with one paired mouse, and the K70 CORE
//! RGB TKL with an acknowledgement for every packet, ported from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac. Everything is
//! simulated only. Headsets and the rest of the family are not
//! claimed.
pub mod acknowledged;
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
    leds: usize,
    /// Key table of a matrix keyboard, chosen by the layout it reports.
    layout: Option<&'static matrix_layouts::MatrixLayout>,
    /// Upstream's software controller: colour blocks on any endpoint.
    colour_blocks: bool,
    /// Resend the last frame once it is 30 s old.
    keepalive: bool,
    write_cmd: u8,
    light_ctrl: u8,
    /// The last colours sent, resent by the keepalive.
    last_frame: Option<Vec<[u8; 3]>>,
    /// Ticks since the last frame was sent.
    ticks_since_frame: u64,
}

impl Active {
    fn send(&self, h: &mut dyn Hid, colors: &[[u8; 3]]) -> Result<(), ModuleError> {
        if colors.len() != self.leds {
            return Err(err("colour count does not match the device's LEDs"));
        }
        // A matrix keyboard receives its whole buffer, not only the used slots.
        let buffer = match self.layout {
            Some(layout) => session::matrix_buffer(layout, colors)?,
            None => colors.to_vec(),
        };
        if self.colour_blocks {
            session::frame_software(h, self.write_cmd, self.light_ctrl, &buffer)
        } else {
            session::frame_hardware(h, self.write_cmd, self.light_ctrl, &buffer)
        }
    }
}

#[derive(Debug, Clone)]
enum Session {
    Standard(Active),
    Acknowledged(acknowledged::Session),
}

#[derive(Default)]
pub struct CorsairPeripheralV2 {
    active: Option<Session>,
}

fn capabilities(name: String, kind: DeviceKind, zone: &str, leds: usize) -> Capabilities {
    Capabilities {
        name,
        kind,
        layout: LedLayout {
            width: leds as u16,
            height: 1,
            leds: (0..leds)
                .map(|n| Led {
                    name: format!("LED {}", n + 1),
                    pos: (n as u16, 0),
                })
                .collect(),
        },
        firmware: None,
        restore: Restore::LastFrame,
        zones: vec![Zone {
            name: zone.into(),
            leds,
        }],
    }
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
        let model = id.model.unwrap_or_else(|| "Corsair V2 device".into());
        if i.pid == acknowledged::K70_CORE_TKL_PID {
            let session = acknowledged::Session::open(h)?;
            let leds = session.layout.led_values.len();
            self.active = Some(Session::Acknowledged(session));
            return Ok(capabilities(model, DeviceKind::Keyboard, "Keyboard", leds));
        }
        let session::Opened { pid, write_cmd } = session::open(h)?;
        let wireless = write_cmd == protocol::WRITE_WIRELESS_ID;
        let leds = session::leds_for_pid(u32::from(pid)).ok_or_else(|| err("unknown PID"))?;
        let is_keyboard = session::is_keyboard_pid(pid);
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
            session::matrix_layout_named(pid, session::keyboard_layout(h, write_cmd)?)
        } else {
            None
        };
        let leds = layout.map_or(leds, |l| l.led_values.len());
        session::enter_software_mode(h, write_cmd)?;
        self.active = Some(Session::Standard(Active {
            leds,
            layout,
            colour_blocks: table::software_controller(i),
            keepalive: wireless || is_keyboard || software.is_some(),
            write_cmd,
            light_ctrl,
            last_frame: None,
            ticks_since_frame: 0,
        }));

        let (kind, zone_name) = if is_keyboard {
            (DeviceKind::Keyboard, "Keyboard")
        } else if software.is_some_and(|d| d.mousemat) {
            (DeviceKind::Mousemat, "Mousemat")
        } else {
            (DeviceKind::Mouse, "Mouse")
        };
        let name = if wireless {
            table::device_name(pid).map_or(model, Into::into)
        } else {
            model
        };
        Ok(capabilities(name, kind, zone_name, leds))
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let rgb: Vec<[u8; 3]> = colors.iter().map(|c| [c.r, c.g, c.b]).collect();
        match self.active.as_mut() {
            Some(Session::Standard(a)) => {
                a.send(h, &rgb)?;
                a.last_frame = Some(rgb);
                a.ticks_since_frame = 0;
                Ok(())
            }
            Some(Session::Acknowledged(s)) => s.frame(h, &rgb),
            None => Err(err("Corsair V2 module is not initialized")),
        }
    }

    /// Keepalive: the last frame is resent once it is 30 s old, as OpenRGB does
    /// (its check is `> 30 s`; this repeat happens at 30 s, never later).
    fn tick_interval_ms(&self) -> Option<u64> {
        match &self.active {
            Some(Session::Standard(a)) if !a.keepalive => None,
            Some(_) => Some(TICK_MS),
            None => None,
        }
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        match self.active.as_mut() {
            Some(Session::Standard(a)) if a.keepalive => {
                a.ticks_since_frame += 1;
                if let Some(last) = &a.last_frame {
                    if session::keepalive_due(a.ticks_since_frame * TICK_MS) {
                        a.send(h, last)?;
                        a.ticks_since_frame = 0;
                    }
                }
                Ok(())
            }
            Some(Session::Acknowledged(s)) => s.tick(h),
            _ => Ok(()),
        }
    }

    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        // Return the device to hardware mode, as OpenRGB's destructor does.
        match self.active.take() {
            Some(Session::Standard(a)) => session::restore_hardware_mode(h, a.write_cmd),
            Some(Session::Acknowledged(s)) => s.close(h),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
