// SPDX-License-Identifier: GPL-2.0-or-later
//
// freeRGB hardware module "razer-keyboard": the Razer keyboards and Blade
// laptops that upstream names through a keyboard layout map. They use the same
// feature reports as the devices of "razer-chroma"; tables, reports and the
// device guard come from that module.
//
// Ported from OpenRGB RazerController.cpp (SetLEDs) and RGBController_Razer.cpp.
// Copyright (C) 2021 Adam Honse (CalcProgrammer1) and OpenRGB contributors.
// Modified for freeRGB (see PROVENANCE.md): LEDs are named by matrix position,
// not by key.

use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo, Restore,
    MODULE_API,
};
use freergb_module_razer_chroma::devices_table::DETECTORS;
use freergb_module_razer_chroma::guard::DeviceGuard;
use freergb_module_razer_chroma::layout;
use freergb_module_razer_chroma::report::{Report, Target, REPORT_LEN};
use freergb_module_razer_chroma::table::{self, Device, Matrix};
use std::thread::sleep;
use std::time::Duration;

pub const MODULE_ID: &str = "razer-keyboard";

fn ms(n: u64) {
    sleep(Duration::from_millis(n));
}

/// Why a keyboard-layout device cannot be driven through the plain matrix.
fn unsupported_reason(d: &Device) -> Option<&'static str> {
    let header = match d.matrix {
        Matrix::Extended => 5,
        Matrix::Standard => 4,
        Matrix::Linear => 2,
        _ => return Some("this matrix type is not ported"),
    };
    // The keys fill whole rows; further zones follow without a gap, and the
    // last row may be incomplete (BlackWidow V4).
    let keys_fill_rows = d.zones.first().is_some_and(|z| z.cols == d.cols);
    if d.rows == 0 || d.cols == 0 || !keys_fill_rows || d.led_count() > (d.rows * d.cols) as usize {
        return Some("zone table does not cover the device matrix");
    }
    (header + d.cols as usize * 3 > 80).then_some("row does not fit one report")
}

/// LEDs shown to the user: without the places that have no light.
fn led_count(d: &Device) -> usize {
    d.visible_zones().map(|z| (z.rows * z.cols) as usize).sum()
}

/// The colour of every matrix cell; cells without a light are dark.
fn cells(d: &Device, colors: &[Rgb]) -> Vec<Rgb> {
    let mut colors = colors.iter().copied();
    let mut cells = Vec::new();
    for zone in d.zones {
        let leds = (zone.rows * zone.cols) as usize;
        if zone.is_void() {
            cells.resize(cells.len() + leds, Rgb::default());
        } else {
            cells.extend(colors.by_ref().take(leds));
        }
    }
    cells.resize((d.rows * d.cols) as usize, Rgb::default());
    cells
}

/// Claims only the keyboard-layout devices; everything else belongs to
/// "razer-chroma" or is not ported.
pub fn identify(i: &InterfaceInfo) -> (Option<&'static Device>, Identification) {
    let device = DETECTORS
        .iter()
        .find(|d| d.matches(i))
        .filter(|d| d.function == "DetectRazerControllers")
        .and_then(|_| table::device(i.pid))
        .filter(|d| d.keyboard_layout);
    let reason = match device {
        Some(d) => unsupported_reason(d),
        None => Some("not a Razer keyboard of this module"),
    };
    (
        device.filter(|_| reason.is_none()),
        Identification {
            supported: reason.is_none(),
            model: device.map(|d| d.name.to_owned()),
            kind: device.map(|d| d.kind),
            reason: reason.map(str::to_owned),
        },
    )
}

#[derive(Default)]
pub struct RazerKeyboard {
    active: Option<(&'static Device, Target)>,
    guard: DeviceGuard,
}

impl RazerKeyboard {
    fn send(&self, hid: &mut dyn Hid, report: Report) -> Result<(), ModuleError> {
        let report = report.sealed();
        let _lock = self.guard.lock();
        hid.send_feature(&report.0)?;
        Ok(())
    }

    /// razer_get_firmware: send, wait 5 ms, read the response.
    fn firmware(&self, hid: &mut dyn Hid, target: Target) -> Result<Option<String>, ModuleError> {
        let request = target.get_firmware();
        ms(2);
        self.send(hid, request.clone())?;
        ms(5);
        let bytes = hid.get_feature(&[target.report_id], REPORT_LEN)?;
        let mut response = [0u8; REPORT_LEN];
        let n = bytes.len().min(REPORT_LEN);
        response[..n].copy_from_slice(&bytes[..n]);
        let response = Report(response);
        Ok(response
            .answers(&request.sealed())
            .then(|| format!("v{}.{}", response.args()[0], response.args()[1])))
    }

    /// RazerController::SetLEDs: one report per matrix row, then apply.
    fn set_leds(&self, hid: &mut dyn Hid, colors: &[Rgb]) -> Result<(), ModuleError> {
        let Some((device, target)) = self.active else {
            return Err(ModuleError::new(ErrorCode::Protocol, "not initialized"));
        };
        if colors.len() != led_count(device) {
            return Err(ModuleError::new(ErrorCode::Protocol, "wrong frame size"));
        }
        let cols = device.cols as usize;
        for (row, line) in cells(device, colors).chunks(cols).enumerate() {
            let rgb: Vec<u8> = line.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
            let stop = (cols - 1) as u8;
            ms(1);
            let report = match device.matrix {
                Matrix::Standard => target.frame_standard(row as u8, 0, stop, &rgb),
                Matrix::Extended => target.frame_extended(row as u8, 0, stop, &rgb),
                _ => target.frame_linear(0, stop, &rgb),
            };
            self.send(hid, report)?;
        }
        ms(1);
        let report = match device.matrix {
            Matrix::Extended => target.mode_custom_extended(),
            _ => target.mode_custom_standard(),
        };
        self.send(hid, report)
    }
}

impl Module for RazerKeyboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "razer-keyboard".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        identify(i).1
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let (device, identification) = identify(i);
        let device = device.ok_or_else(|| {
            ModuleError::new(
                ErrorCode::Unsupported,
                identification.reason.unwrap_or_default(),
            )
        })?;
        let target = Target {
            report_id: device.report_index(),
            transaction_id: device.transaction_id,
            led_id: device.led_id,
        };
        let firmware = self.firmware(hid, target)?;
        // Direct mode selected: brightness = max (RGBController_Razer).
        let brightness = match device.matrix {
            Matrix::Standard | Matrix::Linear => {
                target.brightness_standard(device.max_brightness())
            }
            _ => target.brightness_extended(device.max_brightness()),
        };
        self.send(hid, brightness)?;
        self.active = Some((device, target));
        let (layout, zones) = layout(device);
        Ok(Capabilities {
            name: device.name.into(),
            kind: device.kind,
            layout,
            firmware,
            restore: Restore::LastFrame,
            zones,
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        self.set_leds(hid, colors)
    }

    /// Nothing is saved to flash; the stored effect returns on power cycle.
    fn shutdown(&mut self, final_color: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if let (Some(color), Some((device, _))) = (final_color, self.active) {
            self.set_leds(hid, &vec![color; led_count(device)])?;
        }
        self.active = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
