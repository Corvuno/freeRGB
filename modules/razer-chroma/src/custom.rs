// SPDX-License-Identifier: GPL-2.0-or-later
//! Devices of `RAZER_MATRIX_TYPE_CUSTOM`: each has its own way to take colours
//! (`razer_set_custom_frame`, `razer_set_mode_custom` in RazerController.cpp).
use crate::report::{Report, Target};
use crate::table::Device;
use freergb_core::Rgb;

const SCROLL_WHEEL: u8 = 0x01;
const LOGO: u8 = 0x04;
const BACKLIGHT: u8 = 0x05;

const ORBWEAVER_CHROMA: u16 = 0x0207;
const NAGA_EPIC_CHROMA: u16 = 0x003E;

/// Hardware LED and the layout LED whose colour it gets, in sending order.
/// Upstream sends the DeathAdder Chroma's first colour to the scroll wheel
/// although its zone table calls that zone "Logo"; here the name decides.
fn single_leds(pid: u16) -> Option<&'static [(u8, usize)]> {
    Some(match pid {
        0x0208 => &[(BACKLIGHT, 0)],
        0x0043 => &[(SCROLL_WHEEL, 1), (LOGO, 0)],
        NAGA_EPIC_CHROMA => &[(SCROLL_WHEEL, 0), (BACKLIGHT, 1)],
        0x0024 | 0x0025 => &[(SCROLL_WHEEL, 0)],
        _ => return None,
    })
}

pub fn supported(device: &Device) -> bool {
    device.pid == ORBWEAVER_CHROMA || single_leds(device.pid).is_some()
}

/// Only the Orbweaver takes a brightness report.
pub fn has_brightness(device: &Device) -> bool {
    device.pid == ORBWEAVER_CHROMA
}

/// One step of a frame: wait `delay_ms`, then send the report.
pub struct Step {
    pub delay_ms: u64,
    pub report: Report,
}

/// `SetLEDs` for one of these devices.
pub fn frame(device: &Device, target: Target, colors: &[Rgb]) -> Vec<Step> {
    let color = |n: usize| colors.get(n).copied().unwrap_or_default();
    if let Some(leds) = single_leds(device.pid) {
        // 1 ms before the colours and before the effects; the Naga Epic also
        // needs it between two reports of a kind.
        let delay = |n: usize| u64::from(n == 0 || device.pid == NAGA_EPIC_CHROMA);
        let set = leds.iter().enumerate().map(|(n, &(led, index))| Step {
            delay_ms: delay(n),
            report: target.led_color(led, color(index)),
        });
        let apply = leds.iter().enumerate().map(|(n, &(led, _))| Step {
            delay_ms: delay(n),
            report: target.led_static(led),
        });
        return set.chain(apply).collect();
    }
    // Orbweaver: the 4x5 keys sit in rows 1..=4, columns 1..=5 of the
    // hardware matrix; the last row has a gap after its first key.
    let cols = device.cols as usize;
    let mut steps: Vec<Step> = (0..device.rows as usize)
        .map(|row| {
            let mut line: Vec<Rgb> = (0..cols).map(|col| color(row * cols + col)).collect();
            if row == 3 {
                line.insert(1, Rgb::default());
            }
            let rgb: Vec<u8> = line.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
            Step {
                delay_ms: 1,
                report: target.frame_standard(row as u8 + 1, 1, line.len() as u8, &rgb),
            }
        })
        .collect();
    steps.push(Step {
        delay_ms: 1,
        report: target.mode_custom_standard(),
    });
    steps
}
