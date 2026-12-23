// SPDX-License-Identifier: GPL-2.0-or-later
//! Cooler Master ARGB controller (0x1011), ARGB ports 1 to 4 in direct mode.
//! Only firmware 0023 and 0028 are accepted, as upstream `GetVersion` does.
//! The RGB header (port 5) and the non-direct modes are not ported.
pub mod devices_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::probe::Hid as ProbeHid;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "coolermaster-argb";

#[derive(Default)]
pub struct CoolerMasterArgb {
    active: bool,
    serial_ok: bool,
    counts: Vec<usize>,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

impl Module for CoolerMasterArgb {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CoolerMasterController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn probe(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn ProbeHid,
    ) -> Result<Identification, ModuleError> {
        let serial = hid.serial_string()?.unwrap_or_default();
        self.serial_ok =
            serial == devices_table::SERIAL_FW0023 || serial == devices_table::SERIAL_FW0028;
        let mut id = table::identify(i);
        id.supported = self.serial_ok;
        if self.serial_ok {
            id.reason = None;
        }
        Ok(id)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.initialize_with_zones(i, None, h)
    }

    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        zones: Option<&[Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !self.serial_ok {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "Cooler Master ARGB firmware serial was not verified by probe",
            ));
        }
        let zones = zones.ok_or_else(|| {
            ModuleError::new(
                ErrorCode::Unsupported,
                "Cooler Master ARGB needs LED counts per port",
            )
        })?;
        if zones.len() > report::PORTS {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "more zones than ARGB ports",
            ));
        }
        self.counts = zones.iter().map(|z| z.leds).collect();
        for (port, z) in zones.iter().enumerate() {
            if z.leds > report::MAX_LEDS_PER_PORT {
                return Err(ModuleError::new(
                    ErrorCode::Unsupported,
                    "more than 48 LEDs on an ARGB port",
                ));
            }
            h.write(&report::led_count(port, z.leds as u8))
                .map_err(err)?;
        }
        h.write(&report::enable_direct()).map_err(err)?;
        self.active = true;
        let mut leds = Vec::new();
        for (port, z) in zones.iter().enumerate() {
            for n in 0..z.leds {
                leds.push(Led {
                    name: format!("{} {}", z.name, n + 1),
                    pos: (port as u16, n as u16),
                });
            }
        }
        let total: usize = self.counts.iter().sum();
        if total == 0 {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "no LEDs configured",
            ));
        }
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Cooler Master ARGB".into()),
            kind: DeviceKind::Accessory,
            layout: LedLayout {
                width: zones.len().max(1) as u16,
                height: zones.iter().map(|z| z.leds).max().unwrap_or(0) as u16,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: zones.to_vec(),
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let total: usize = self.counts.iter().sum();
        if !self.active || colors.len() != total {
            return Err(err("invalid Cooler Master ARGB frame"));
        }
        let mut start = 0usize;
        for (port, &n) in self.counts.iter().enumerate() {
            for p in report::direct_frame(port, &colors[start..start + n]) {
                h.write(&p).map_err(err)?;
            }
            start += n;
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
