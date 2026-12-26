// SPDX-License-Identifier: GPL-2.0-or-later
pub mod devices_table;
pub mod g502x;
pub mod keyboards;
mod keyboards_table;
pub mod report;
pub mod table;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
pub const MODULE_ID: &str = "logitech";
#[derive(Default)]
pub struct Logitech {
    active: bool,
    leds: usize,
    handler: &'static str,
    hidpp_idx: u8,
    hidpp_rgb_idx: u8,
    hidpp_zones: Vec<u8>,
    hidpp_fp8070: bool,
    hidpp_perkey: bool,
    hidpp_headset: bool,
    /// Set while the device is a G502 X PLUS, which has its own driver.
    g502x: Option<g502x::G502x>,
}
fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}
fn hidpp_call(
    h: &mut dyn Hid,
    feature: u8,
    function: u8,
    data: &[u8],
) -> Result<Vec<u8>, ModuleError> {
    let expected = function & 0xf0;
    let mut last = None;
    for _ in 0..3 {
        h.write(&report::hidpp(feature, function, data))
            .map_err(err)?;
        let response = h.read(20, 250).map_err(err)?;
        if response.len() >= 4
            && response[0] == 0x11
            && response[1] == 2
            && response[2] == feature
            && response[3] & 0xf0 == expected
        {
            return Ok(response);
        }
        last = Some("unexpected HID++ response");
    }
    Err(err(last.unwrap_or("HID++ request failed")))
}
fn discover_rgb_effects(h: &mut dyn Hid) -> Result<(u8, bool, usize), ModuleError> {
    let mut response = hidpp_call(h, 0, 0, &[0x80, 0x71])?;
    let mut feature = response.get(4).copied().unwrap_or(0);
    let mut fp8070 = false;
    if feature == 0 {
        response = hidpp_call(h, 0, 0, &[0x80, 0x70])?;
        feature = response.get(4).copied().unwrap_or(0);
        fp8070 = true;
    }
    if feature == 0 {
        return Err(err("Logitech RGB effects feature is unavailable"));
    }
    let count_data = if fp8070 {
        Vec::new()
    } else {
        vec![0xff, 0xff, 0, 0, 0]
    };
    response = hidpp_call(h, feature, 0, &count_data)?;
    let count = if fp8070 {
        usize::from(response.get(4).copied().unwrap_or(0))
    } else {
        usize::from(u16::from_be_bytes([
            response.get(5).copied().unwrap_or(0),
            response.get(6).copied().unwrap_or(0),
        ]))
    };
    Ok((feature, fp8070, count.clamp(1, 240)))
}
fn optional_root_feature(h: &mut dyn Hid, page: [u8; 2]) -> Result<Option<u8>, ModuleError> {
    h.write(&report::hidpp(0, 0, &page)).map_err(err)?;
    let response = h.read(20, 250).map_err(err)?;
    if response.len() < 4 || response[0] != 0x11 || response[1] != 2 || response[2] != 0 {
        return Err(err("invalid Logitech HID++ root response"));
    }
    if response[3] & 0xf0 != 0 {
        return Ok(None);
    }
    Ok(response.get(4).copied().filter(|x| *x != 0))
}
impl Logitech {
    fn start_g502x(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let mut mouse = g502x::G502x::default();
        let capabilities = mouse.initialize(i, h)?;
        self.g502x = Some(mouse);
        Ok(capabilities)
    }
}
impl Module for Logitech {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechController".into(),
            api: MODULE_API,
        }
    }
    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }
    fn initialize_with_zones(
        &mut self,
        i: &InterfaceInfo,
        z: Option<&[Zone]>,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.g502x = None;
        if g502x::table::device(i).is_some_and(|d| !d.receiver) {
            return self.start_g502x(i, h);
        }
        let id = table::identify(i);
        let handler = table::handler(i).ok_or_else(|| err("unsupported Logitech HID device"))?;
        if !id.supported {
            return Err(err("unsupported Logitech HID device"));
        }
        let receiver_tkl = if handler.ends_with("G915Receiver2") {
            match keyboards::probe_receiver(h) {
                Ok(tkl) => Some(tkl),
                Err(e) if e.code == ErrorCode::Unsupported => return self.start_g502x(i, h),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let default_leds = if handler.contains("G933") {
            2
        } else if handler.contains("X56") {
            1
        } else if handler.contains("KeyboardG213") {
            5
        } else if handler.ends_with("MouseG203L") {
            3
        } else if handler.ends_with("MouseG203") {
            // G203 Prodigy: one Lightsync zone (upstream addLogitechLightsyncMouse1zone).
            1
        } else if handler.contains("KeyboardG815") {
            117
        } else if handler.contains("KeyboardG915") {
            if receiver_tkl.unwrap_or_else(|| {
                id.model
                    .as_deref()
                    .is_some_and(|model| model.contains("TKL"))
            }) {
                95
            } else {
                117
            }
        } else if handler.contains("G600") || handler.contains("MouseGPRO") {
            1
        } else if handler.contains("MouseG303") || handler.contains("MouseG403") {
            2
        } else {
            20
        };
        let lightspeed =
            handler.contains("DetectLogitechWireless") || handler.contains("DetectLogitechWired");
        if handler.contains("HIDPP20") {
            if let Some(headset_idx) = optional_root_feature(h, [0x06, 0x20])? {
                self.hidpp_idx = headset_idx;
                self.hidpp_headset = true;
                hidpp_call(h, headset_idx, 0x80, &[1])?;
                let response = hidpp_call(h, headset_idx, 0x10, &[])?;
                let count = usize::from(response.get(4).copied().unwrap_or(0)).clamp(1, 15);
                self.hidpp_zones = (0..count)
                    .map(|n| response.get(5 + n).copied().unwrap_or(n as u8))
                    .collect();
            } else {
                let (rgb_idx, fp8070, rgb_count) = discover_rgb_effects(h)?;
                self.hidpp_rgb_idx = rgb_idx;
                self.hidpp_fp8070 = fp8070;
                let response = hidpp_call(h, 0, 0, &[0x80, 0x81])?;
                let perkey_idx = response.get(4).copied().unwrap_or(0);
                let mut zones = Vec::new();
                for page in 0..3u8 {
                    if perkey_idx == 0 {
                        break;
                    }
                    let response = hidpp_call(h, perkey_idx, 0, &[0, page, 0])?;
                    for bit in 0..112u8 {
                        if page == 0 && bit == 0 {
                            continue;
                        }
                        let byte = response.get(6 + usize::from(bit / 8)).copied().unwrap_or(0);
                        if byte & (1 << (bit % 8)) != 0 {
                            zones.push(page.saturating_mul(112).saturating_add(bit));
                        }
                    }
                }
                self.hidpp_zones = zones;
                self.hidpp_perkey = perkey_idx != 0 && !self.hidpp_zones.is_empty();
                if self.hidpp_perkey {
                    self.hidpp_idx = perkey_idx;
                } else {
                    self.hidpp_idx = rgb_idx;
                    self.hidpp_zones = (0..rgb_count).map(|n| n as u8).collect();
                }
            }
        } else if lightspeed {
            let (feature, fp8070, count) = discover_rgb_effects(h)?;
            self.hidpp_idx = feature;
            self.hidpp_fp8070 = fp8070;
            self.hidpp_zones = (0..count).map(|n| n as u8).collect();
        }
        let default_leds = if handler.contains("HIDPP20") || lightspeed {
            self.hidpp_zones.len()
        } else {
            default_leds
        };
        // Keyboards with a key table have a fixed size.
        let keys = keyboards::layout(handler, default_leds);
        self.leds = z
            .filter(|_| keys.is_none())
            .map(|x| x.iter().map(|q| q.leds).sum())
            .unwrap_or(default_leds)
            .clamp(1, 240);
        self.active = true;
        self.handler = handler;
        if handler.contains("G933") {
            // upstream: RGBController_LogitechG933.cpp DeviceUpdateMode sends
            // SetDirectMode(zone) [0x11, 0xFF, 0x04, 0xCA, zone] for every LED zone
            // before the first direct-mode frame.
            for zone in 0..self.leds {
                h.write(&report::g933_direct(zone as u8)).map_err(err)?;
            }
        }
        if handler.contains("MouseG203L") {
            h.write(&report::g203l_init()).map_err(err)?;
        }
        if handler.contains("KeyboardG815") {
            for p in report::g815_init() {
                h.write(&p).map_err(err)?;
            }
        }
        if handler.contains("KeyboardG915") {
            let wired = handler.contains("Wired");
            for p in report::g915_init(wired) {
                h.write(&p).map_err(err)?;
            }
        }
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Logitech".into()),
            kind: if keys.is_some() {
                DeviceKind::Keyboard
            } else {
                DeviceKind::Accessory
            },
            layout: keys.unwrap_or_else(|| LedLayout {
                width: self.leds as u16,
                height: 1,
                leds: (0..self.leds)
                    .map(|n| Led {
                        name: format!("LED {}", n + 1),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            }),
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![Zone {
                name: "Logitech".into(),
                leds: self.leds,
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
    fn frame(&mut self, c: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if let Some(mouse) = &mut self.g502x {
            return mouse.frame(c, h);
        }
        if !self.active || c.len() != self.leds {
            return Err(err("invalid Logitech frame"));
        }
        if self.handler.contains("G933") {
            for (zone, color) in c.iter().enumerate() {
                h.write(&report::g933(zone, *color)).map_err(err)?;
            }
        } else if self.handler.contains("X56") {
            h.send_feature(&report::x56_brightness(100)).map_err(err)?;
            h.send_feature(&report::x56_color(c[0])).map_err(err)?;
        } else if self.handler.contains("KeyboardG213") {
            for (zone, color) in c.iter().enumerate() {
                h.write(&report::g213(zone, *color)).map_err(err)?;
            }
        } else if self.handler.contains("G600") {
            h.send_feature(&report::g600(0, 0, c[0])).map_err(err)?;
        } else if self.handler.contains("HIDPP20") && self.hidpp_headset {
            for (zone, color) in c.iter().enumerate() {
                let id = self.hidpp_zones.get(zone).copied().unwrap_or(zone as u8);
                hidpp_call(h, self.hidpp_idx, 0x50, &report::headset_zone(*color, id))?;
            }
            hidpp_call(h, self.hidpp_idx, 0x60, &report::headset_end())?;
        } else if self.handler.contains("HIDPP20") && self.hidpp_perkey {
            for (offset, colors) in c.chunks(4).enumerate() {
                let mut data = [0; 16];
                for (n, color) in colors.iter().enumerate() {
                    let zone = self
                        .hidpp_zones
                        .get(offset * 4 + n)
                        .copied()
                        .unwrap_or(n as u8);
                    data[n * 4..n * 4 + 4].copy_from_slice(&[zone, color.r, color.g, color.b]);
                }
                hidpp_call(h, self.hidpp_idx, 0x10, &data[..colors.len() * 4])?;
            }
            hidpp_call(h, self.hidpp_idx, 0x70, &[])?;
        } else if self.handler.contains("HIDPP20") {
            for (zone, color) in c.iter().enumerate() {
                let frame = report::lightspeed_effect(
                    self.hidpp_rgb_idx,
                    self.hidpp_fp8070,
                    zone as u8,
                    *color,
                );
                hidpp_call(
                    h,
                    self.hidpp_rgb_idx,
                    if self.hidpp_fp8070 { 0x30 } else { 0x10 },
                    &frame[4..20],
                )?;
            }
        } else if self.handler.contains("DetectLogitechWireless")
            || self.handler.contains("DetectLogitechWired")
        {
            for (zone, color) in c.iter().enumerate() {
                hidpp_call(
                    h,
                    self.hidpp_idx,
                    if self.hidpp_fp8070 { 0x30 } else { 0x10 },
                    &report::lightspeed_effect(
                        self.hidpp_idx,
                        self.hidpp_fp8070,
                        zone as u8,
                        *color,
                    )[4..20],
                )?;
            }
        } else if self.handler.contains("MouseG203L") {
            h.write(&report::g203l(c)).map_err(err)?;
            h.write(&report::g203_apply()).map_err(err)?;
        } else if self.handler.ends_with("MouseG203") {
            // The G203 Prodigy uses the Lightsync 1-zone path with a direct-mode
            // switch, not the G203 Lightsync packets. Refuse rather than send them.
            return Err(err(
                "G203 Prodigy needs the Lightsync 1-zone path with direct-mode switch; not ported",
            ));
        } else if self.handler.contains("MouseG303")
            || self.handler.contains("MouseG403")
            || self.handler.contains("MouseGPRO")
        {
            let function = if self.handler.contains("MouseGPRO") {
                0x3c
            } else {
                0x3a
            };
            for (zone, color) in c.iter().enumerate() {
                h.write(&report::lightsync(function, zone, *color))
                    .map_err(err)?;
            }
        } else if self.handler.contains("KeyboardG815") {
            keyboards::g815_frame(c, h)?;
        } else if self.handler.contains("KeyboardG915") {
            let wired = self.handler.contains("Wired");
            for (n, color) in c.iter().enumerate() {
                h.write(&report::g915_little(wired, report::g915_key(n), *color))
                    .map_err(err)?;
            }
            h.write(&report::g915_commit(wired)).map_err(err)?;
        } else {
            // Every supported handler is fully ported above; an uncovered path is a
            // programming error, not a generic packet to guess.
            return Err(err("uncovered Logitech frame path"));
        }
        Ok(())
    }
    fn tick_interval_ms(&self) -> Option<u64> {
        self.g502x.as_ref().and_then(Module::tick_interval_ms)
    }
    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.g502x.as_mut().map_or(Ok(()), |mouse| mouse.tick(h))
    }
    fn shutdown(&mut self, color: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.active = false;
        match self.g502x.take() {
            Some(mut mouse) => mouse.shutdown(color, h),
            None => Ok(()),
        }
    }
}
#[cfg(test)]
mod tests;
