// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod layouts;
pub mod report;
pub mod table;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "corsair-peripheral";
#[derive(Default)]
pub struct CorsairPeripheral {
    active: bool,
    kind: u8, // 0=unknown,1=mouse,2=mat,3=headset,4=keyboard
    keyboard: Option<&'static layouts::Layout>,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
fn firmware_type(h: &mut dyn Hid) -> Result<u8, ModuleError> {
    for _ in 0..10usize {
        let mut buf = vec![0u8; 65];
        buf[1] = 0x0E;
        buf[2] = 0x01;
        if h.write(&buf).is_ok() {
            match h.read(65, 1000) {
                Ok(v) if v.len() > 0x15 && matches!(v[0x14], 0xC0..=0xC2) => {
                    return Ok(v[0x14]);
                }
                _ => {}
            }
        }
        let mut buf = vec![0u8; 65];
        buf[1] = 0x0E;
        buf[2] = 0x01;
        let _ = h.send_feature(&buf);
        if let Ok(v) = h.get_feature(&[0x00], 65) {
            if v.len() > 0x15 && matches!(v[0x14], 0xC0..=0xC2) {
                return Ok(v[0x14]);
            }
        }
    }
    Err(err("could not determine firmware type"))
}
impl Module for CorsairPeripheral {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CorsairPeripheralController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        let typ = firmware_type(h)?;
        self.keyboard = table::keyboard_layout(i.pid);
        if self.keyboard.is_some() != (typ == 0xC0) {
            return Err(err("device type does not match the product"));
        }
        let mut size = (1u16, 0u16);
        // C0 keyboard, C1 mouse, C2 mousemat (default) or headset stand.
        let (kind, leds, layout, zones, kind_byte, k) = match typ {
            0xC1 => {
                let (l, z) = mouse_layout();
                (DeviceKind::Mouse, 15usize, l, z, 0x01u8, 1u8)
            }
            0xC2 if i.pid == 0x0a34 => (
                DeviceKind::LightingController,
                9usize,
                (0..9usize)
                    .map(|n| Led {
                        name: format!("Stand LED {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
                Zone {
                    name: "Base".into(),
                    leds: 9,
                },
                0x03u8,
                3u8,
            ),
            0xC2 => (
                DeviceKind::LightingController,
                15usize,
                (0..15usize)
                    .map(|n| Led {
                        name: format!("Mousemat LED {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
                Zone {
                    name: "Mousemat".into(),
                    leds: 15,
                },
                0x04u8,
                2u8,
            ),
            0xC0 => {
                let map = self.keyboard.ok_or_else(|| err("no keyboard layout"))?;
                let leds: Vec<Led> = map
                    .names
                    .iter()
                    .zip(map.pos)
                    .map(|(&name, &pos)| Led {
                        name: name.into(),
                        pos,
                    })
                    .collect();
                size = leds
                    .iter()
                    .fold((0, 0), |(w, h), l| (w.max(l.pos.0 + 1), h.max(l.pos.1 + 1)));
                let count = leds.len();
                let zone = Zone {
                    name: "Keyboard".into(),
                    leds: count,
                };
                (DeviceKind::Keyboard, count, leds, zone, 0x03u8, 4u8)
            }
            _ => return Err(err("unknown device type")),
        };
        // Upstream's SpecialFunctionControl, for everything but keyboards.
        if k != 4 {
            h.write(&report::special_function(true)).map_err(err)?;
        }
        // LightingControl software
        h.write(&report::lighting_control_header_bytes(kind_byte))
            .map_err(err)?;
        self.active = true;
        self.kind = k;
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Corsair peripheral".into()),
            kind,
            layout: LedLayout {
                width: size.0.max(1),
                height: if size.1 == 0 { leds as u16 } else { size.1 },
                leds: layout,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![zones],
        })
    }
    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active {
            return Err(err("Corsair peripheral module is not initialized"));
        }
        if self.kind == 1 {
            if colors.len() != 15 {
                return Err(err("invalid mouse frame"));
            }
            h.write(&report::mouse_direct(colors)).map_err(err)?;
        } else if self.kind == 2 {
            if colors.len() != 15 {
                return Err(err("invalid mousemat frame"));
            }
            h.write(&report::mousemat_direct(colors)).map_err(err)?;
        } else if self.kind == 3 {
            if colors.len() != 9 {
                return Err(err("invalid headset stand frame"));
            }
            h.write(&report::stand_direct(colors)).map_err(err)?;
        } else if let (4, Some(map)) = (self.kind, self.keyboard) {
            if colors.len() != map.keys.len() {
                return Err(err("invalid keyboard frame"));
            }
            for packet in report::keyboard(colors, map) {
                h.write(&packet).map_err(err)?;
            }
        } else {
            return Err(err("unsupported device"));
        }
        Ok(())
    }
    fn shutdown(
        &mut self,
        _: Option<freergb_core::Rgb>,
        h: &mut dyn Hid,
    ) -> Result<(), ModuleError> {
        // Hand the special buttons back to the device, as SwitchMode(false) does.
        if self.active && self.kind != 4 {
            h.write(&report::special_function(false)).map_err(err)?;
        }
        self.active = false;
        Ok(())
    }
}
fn mouse_layout() -> (Vec<Led>, Zone) {
    (
        (0..15usize)
            .map(|n| Led {
                name: format!("Mouse LED {}", n + 1),
                pos: (n as u16, 0),
            })
            .collect(),
        Zone {
            name: "Mouse".into(),
            leds: 15,
        },
    )
}
#[cfg(test)]
mod tests;
