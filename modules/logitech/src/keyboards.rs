// SPDX-License-Identifier: GPL-2.0-or-later
//! G813/G815, the G915 family layouts and the shared C547 receiver.
use crate::keyboards_table::{G815, G915, G915_TKL};
use crate::report;
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{ErrorCode, InterfaceInfo, ModuleError};

const G815_HANDLER: &str = "DetectLogitechKeyboardG815";
const RECEIVER_HANDLER: &str = "DetectLogitechKeyboardG915Receiver2";

/// Interface, usage page and usage of the HID collection OpenRGB opens for the handlers
/// ported here. The older handlers match on vendor and product alone.
pub fn lighting_interface(handler: &str) -> Option<(i32, u16, u16)> {
    match handler {
        // upstream: REGISTER_HID_DETECTOR_IP(.., 1, 0xFF43), usage 0x0602
        G815_HANDLER => Some((1, 0xff43, 0x0602)),
        // upstream: REGISTER_HID_DETECTOR_IPU(.., 2, 0xFF00, 2)
        RECEIVER_HANDLER => Some((2, 0xff00, 2)),
        _ => None,
    }
}

pub fn interface_matches(handler: &str, i: &InterfaceInfo) -> bool {
    lighting_interface(handler).is_none_or(|at| at == (i.interface, i.usage_page, i.usage))
}

/// Asks the device behind the C547 receiver for its name and returns whether it
/// is a G915 TKL. The receiver is shared with other keyboards and with mice, so
/// every other answer (and G915 X, which speaks another protocol) is refused.
pub fn probe_receiver(h: &mut dyn Hid) -> Result<bool, ModuleError> {
    // upstream: ProbeG915ReceiverName, device 1, feature 3, function 1. Sent as
    // a long report, because Windows rejects short reports on this collection.
    let mut request = [0; 20];
    request[..4].copy_from_slice(&[0x11, 0x01, 0x03, 0x1e]);
    h.write(&request)?;
    for _ in 0..5 {
        let answer = h.read(20, 200)?;
        if answer.len() >= 8 && answer[..4] == request[..4] {
            let name: Vec<u8> = answer[4..]
                .iter()
                .copied()
                .take_while(|b| *b != 0)
                .collect();
            let name = String::from_utf8_lossy(&name);
            if name.contains("G915") && !name.contains("G915 X") {
                return Ok(name.contains("G915 TKL"));
            }
            break;
        }
    }
    Err(ModuleError::new(
        ErrorCode::Unsupported,
        "the Lightspeed receiver does not report a G915",
    ))
}

/// Real key positions for the G815 and G915 families.
pub fn layout(handler: &str, leds: usize) -> Option<LedLayout> {
    let (table, width) = if handler == G815_HANDLER {
        (G815, 27)
    } else if handler.starts_with("DetectLogitechKeyboardG915") {
        if leds == G915_TKL.len() {
            (G915_TKL, 20)
        } else {
            (G915, 27)
        }
    } else {
        return None;
    };
    (table.len() == leds).then(|| LedLayout {
        width,
        height: 7,
        leds: table
            .iter()
            .map(|&(name, x, y)| Led {
                name: name.into(),
                pos: (x, y),
            })
            .collect(),
    })
}

/// Waits for the keyboard's answer; a missing one is ignored, as upstream does.
fn send(h: &mut dyn Hid, packet: &[u8; 20]) -> Result<(), ModuleError> {
    h.write(packet)?;
    let _ = h.read(20, 300)?;
    Ok(())
}

/// G813/G815 direct frame: up to four `key, r, g, b` entries per packet, then
/// the commit packet.
pub fn g815_frame(colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
    for (chunk, group) in colors.chunks(4).enumerate() {
        let mut p = [0; 20];
        p[..4].copy_from_slice(&[0x11, 0xff, 0x10, 0x1f]);
        for (n, c) in group.iter().enumerate() {
            let key = report::g815_key(chunk * 4 + n);
            p[4 + n * 4..8 + n * 4].copy_from_slice(&[key, c.r, c.g, c.b]);
        }
        if group.len() < 4 {
            p[4 + group.len() * 4] = 0xff;
        }
        send(h, &p)?;
    }
    send(h, &report::g815_commit())
}
