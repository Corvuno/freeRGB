// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

/// upstream `CM_KEYBOARD_WRITE_SIZE`.
pub const PACKET: usize = 65;
/// Read timeout in ms. Upstream `SendCommand` uses a blocking `hid_read`; see PROVENANCE.md.
pub const TIMEOUT_MS: i32 = 250;
/// upstream `CM_MAX_LEDS`-style frame: 8 packets of 16 keys, LED values 0..=127.
pub const SLOTS: usize = 128;

/// upstream `SetControlMode`: `00 41 <mode>`. MODE_FIRMWARE = 0x00, MODE_MANUAL_V2 = 0x02.
pub fn control_mode(mode: u8) -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1] = 0x41;
    b[2] = mode;
    b
}

/// upstream `_GetFirmwareVersion`: `00 01 02`.
pub fn firmware_request() -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1] = 0x01;
    b[2] = 0x02;
    b
}

/// upstream `GetKeyboardLayout`: the first character of the version string at reply[4]
/// ("1.2.1": 1 ANSI, 2 ISO, 3 JIS). Anything else, or no reply, is ANSI, as upstream.
/// Returns the layout code used in the generated table (1 ANSI, 2 ISO, 3 JIS).
pub fn layout_from_firmware(reply: &[u8]) -> u8 {
    match reply.get(4) {
        Some(b'2') => 2,
        Some(b'3') => 3,
        _ => 1,
    }
}

/// upstream `SetLeds`: `colours_by_value` is the frame's colours indexed by LED value (0..128).
/// Eight packets `00 C0 02 <offset> 00` followed by 16 RGB triples, offset = packet index * 2.
pub fn frame(colours_by_value: &[Rgb; SLOTS]) -> Vec<[u8; PACKET]> {
    (0..8)
        .map(|p| {
            let mut b = [0u8; PACKET];
            b[1] = 0xC0;
            b[2] = 0x02;
            b[3] = (p * 2) as u8;
            b[4] = 0x00;
            for j in 0..16 {
                let c = colours_by_value[p * 16 + j];
                b[5 + j * 3] = c.r;
                b[5 + j * 3 + 1] = c.g;
                b[5 + j * 3 + 2] = c.b;
            }
            b
        })
        .collect()
}

/// upstream `rgbColorMap[leds[i].value] = colors[i]`, unused slots black.
pub fn by_value(values: &[u8], colours: &[Rgb]) -> [Rgb; SLOTS] {
    let mut map = [Rgb { r: 0, g: 0, b: 0 }; SLOTS];
    for (v, c) in values.iter().zip(colours) {
        map[*v as usize] = *c;
    }
    map
}
