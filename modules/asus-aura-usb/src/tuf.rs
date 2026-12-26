// SPDX-License-Identifier: GPL-2.0-or-later
//! `AsusAuraTUFKeyboardController`: ROG and TUF keyboards, direct colours only.
//! The save command (50 55) is never sent.
use crate::err;
use crate::tuf_layouts as t;
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{InterfaceInfo, ModuleError};

/// `ASUS_TUF_K7_LAYOUT_UK` and `_US`, the fallbacks for unlisted layouts.
const UK: u8 = 4;
const US: u8 = 17;

pub fn is_claymore(i: &InterfaceInfo) -> bool {
    (i.vid, i.pid, i.interface, i.usage_page) == (0x0b05, 0x184d, 1, 0xff00)
}

/// Sends one packet the way upstream does: drop old input, write, then wait up
/// to 20 ms for the answer.
fn send(hid: &mut dyn Hid, bytes: &[u8]) -> Result<(), ModuleError> {
    for _ in 0..16 {
        if hid.read(65, 0)?.is_empty() {
            break;
        }
    }
    let mut packet = [0; 65];
    packet[1..=bytes.len()].copy_from_slice(bytes);
    hid.write(&packet)?;
    let _ = hid.read(65, 20);
    Ok(())
}

/// `GetNumpadLocation`: the Claymore's number pad is detachable. Upstream picks
/// ANSI, ISO or JIS from the USB release number, which modules do not get, so
/// this uses upstream's default (ANSI); extra keys of the others stay dark.
pub fn claymore_layout(hid: &mut dyn Hid) -> Result<&'static t::Layout, ModuleError> {
    let mut request = [0; 65];
    request[1..3].copy_from_slice(&[0x40, 0x60]);
    hid.write(&request)?;
    let reply = hid.read(65, 100)?;
    let (Some(&a), Some(&b)) = (reply.get(4), reply.get(5)) else {
        return Err(err("the keyboard did not report its number pad"));
    };
    let layouts = match u32::from(b) * 2 + u32::from(a) {
        2 => t::CLAYMORE_NUMPAD_RIGHT,
        3 => t::CLAYMORE_NUMPAD_LEFT,
        _ => t::CLAYMORE_NO_NUMPAD,
    };
    layouts
        .iter()
        .find(|l| l.id == US)
        .ok_or_else(|| err("no table for the Claymore"))
}

/// `AllowRemoteControl(1)` and `(3)`: the Claymore only takes colours after both.
pub fn claymore_take_control(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    send(hid, &[0x41, 1])?;
    send(hid, &[0x41, 3])
}

/// `AllowRemoteControl(0)`: the keyboard shows its own effect again.
pub fn claymore_release(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    send(hid, &[0x41, 0])
}

/// The layouts of a keyboard and whether its LEDs are addressed by key code.
/// The K1 and K5 have five zones, upstream sends 0 as their code.
pub fn model(i: &InterfaceInfo) -> Option<(&'static [t::Layout], bool)> {
    if i.vid != 0x0b05 || i.usage_page != 0xff00 {
        return None;
    }
    let (layouts, interface): (&[t::Layout], i32) = match i.pid {
        0x1875 | 0x18cf | 0x18af => (t::ROG_STRIX_FLARE, 1),
        0x19fe => (t::ROG_STRIX_FLARE_II, 1),
        0x19fc => (t::ROG_STRIX_FLARE_II_ANIMATE, 1),
        0x18f8 | 0x1951 | 0x1b12 | 0x19f6 | 0x19f8 => (t::ROG_STRIX_SCOPE, 1),
        0x1ab3 | 0x1ab5 => (t::ROG_STRIX_SCOPE_II, 1),
        0x1aae => (t::ROG_STRIX_SCOPE_II96_WIRELESS, 1),
        0x1b78 => (t::ROG_STRIX_SCOPE_II96_RX_WIRELESS, 1),
        0x1a83 | 0x1a85 => (t::ROG_AZOTH, 1),
        0x193c | 0x193e => (t::FALCHION, 1),
        0x194b | 0x18aa => (t::TUFK7, 1),
        0x1b30 | 0x1c5e => (t::TUFK3_GAMING_GEN2, 1),
        0x1945 | 0x1899 => (t::TUF_K1, 2),
        _ => return None,
    };
    let per_key = !matches!(i.pid, 0x1945 | 0x1899);
    (i.interface == interface).then_some((layouts, per_key))
}

/// `GetLayout` and the lookup in `SetupZones`: query 12 12, answer in bytes 4
/// and 5. Upstream truncates the number to a byte before using it.
pub fn layout(
    layouts: &'static [t::Layout],
    hid: &mut dyn Hid,
) -> Result<&'static t::Layout, ModuleError> {
    let mut request = [0; 65];
    request[1..3].copy_from_slice(&[0x12, 0x12]);
    hid.write(&request)?;
    let reply = hid.read(65, 100)?;
    let (Some(&region), Some(&number)) = (reply.get(4), reply.get(5)) else {
        return Err(err("the keyboard did not report its layout"));
    };
    let value = (u32::from(region) * 100 + u32::from(number)) as u8;
    let find = |id| layouts.iter().find(|l| l.id == id);
    find(value % 100)
        .or_else(|| find(if value / 100 == 2 { UK } else { US }))
        .ok_or_else(|| err(format!("no table for keyboard layout {value}")))
}

/// `UpdateLeds`: C0 81, the LED count, then code, red, green, blue per LED.
pub fn packets(layout: &t::Layout, per_key: bool, colors: &[Rgb]) -> Vec<[u8; 65]> {
    let keys: Vec<_> = layout.keys.iter().zip(colors).collect();
    keys.chunks(15)
        .map(|chunk| {
            let mut packet = [0; 65];
            packet[1..4].copy_from_slice(&[0xc0, 0x81, chunk.len() as u8]);
            for (slot, (key, c)) in packet[5..].as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
                *slot = [if per_key { key.0 } else { 0 }, c.r, c.g, c.b];
            }
            packet
        })
        .collect()
}
