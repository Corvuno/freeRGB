// SPDX-License-Identifier: GPL-2.0-or-later
//! Packets of upstream `CMKeyboardV2Controller` and its abstract base. Each is 65 bytes: report id 0, then data.
use freergb_core::Rgb;

/// upstream `CM_KEYBOARD_WRITE_SIZE`.
pub const PACKET: usize = 65;
/// Read timeout in ms. Upstream `SendCommand` blocks on `hid_read`; see PROVENANCE.md.
pub const TIMEOUT_MS: i32 = 250;
/// LED count sent in the first colour packet (`nLEDs`, 0xC1 = 193).
pub const LEDS_SENT: u8 = 0xC1;
/// Size of the linear colour map (upstream `CM_MAX_LEDS` = 255 entries).
pub const SLOTS: usize = 255;

fn packet(data: &[u8]) -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1..1 + data.len()].copy_from_slice(data);
    b
}

/// upstream `SetControlMode(mode)`: `00 41 <mode>`. 0x00 firmware, 0x05 manual colour, 0x80 CK552 init.
pub fn control_mode(mode: u8) -> [u8; PACKET] {
    packet(&[0x41, mode])
}

/// upstream `_GetFirmwareVersion`: `00 12 20`.
pub fn firmware_request() -> [u8; PACKET] {
    packet(&[0x12, 0x20])
}

/// upstream `MagicStartupPacket`: six packets, in order.
pub fn magic_startup() -> [[u8; PACKET]; 6] {
    [
        packet(&[0x12]),
        packet(&[0x12, 0x20]),
        packet(&[0x12, 0x01]),
        packet(&[0x12, 0x22]),
        packet(&[0x42, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01]),
        packet(&[0x43, 0x00, 0x00, 0x00, 0x01]),
    ]
}

/// upstream `MagicCommand(id)`. Its meaning is not documented; the bytes are copied from upstream.
pub fn magic(id: u8) -> [u8; PACKET] {
    packet(&[
        0x56, 0x81, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, id, 0x00, 0x00, 0x00, 0xBB, 0xBB, 0xBB,
        0xBB,
    ])
}

/// The `default` case of upstream `Initialize()` (MK750): `MagicCommand(0x0A)`
/// with three `BB` bytes instead of four.
pub fn default_magic() -> [u8; PACKET] {
    packet(&[
        0x56, 0x81, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0A, 0x00, 0x00, 0x00, 0xBB, 0xBB, 0xBB,
    ])
}

/// upstream `SendApplyPacket(0xFF)`: `00 51 28 00 00 FF`. Applies the colours; it does not save them.
pub fn apply() -> [u8; PACKET] {
    packet(&[0x51, 0x28, 0x00, 0x00, 0xFF])
}

/// The init packets upstream `Initialize()` sends for each PID. It runs before every frame.
/// Returns `None` for a PID this module does not handle.
pub fn per_frame_init(pid: u16) -> Option<Vec<[u8; PACKET]>> {
    match pid {
        0x0067 => Some(vec![default_magic()]),
        0x007F => Some(vec![control_mode(0x80), magic(0x01)]),
        0x0157 | 0x0159 => Some(vec![magic(0x09)]),
        0x0149 | 0x014B => {
            let mut v = magic_startup().to_vec();
            v.push(magic(0x09));
            Some(v)
        }
        0x015D | 0x01AB => {
            let mut v = magic_startup().to_vec();
            v.push(magic(0x0C));
            Some(v)
        }
        _ => None,
    }
}

/// Layout code from the firmware reply: the version string is UTF-16LE from byte 8, and its
/// character at index 1 is the layout digit (upstream `GetKeyboardLayout`): '3' JIS, '2' ISO,
/// anything else ANSI. Returns 1 (ANSI), 2 (ISO) or 3 (JIS).
pub fn layout_from_firmware(reply: &[u8]) -> u8 {
    let mut units: Vec<u16> = Vec::new();
    let mut i = 8;
    while i + 1 < reply.len() {
        let u = u16::from_le_bytes([reply[i], reply[i + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        i += 2;
    }
    match String::from_utf16_lossy(&units).as_bytes().get(1) {
        Some(b'3') => 3,
        Some(b'2') => 2,
        _ => 1,
    }
}

/// upstream `GetKeyboardLayout` serial check: "JP" in the product string means JIS, "EU" means ISO.
pub fn apply_product_override(layout: u8, product: &str) -> u8 {
    let mut l = layout;
    if product.contains("JP") {
        l = 3;
    }
    if product.contains("EU") {
        l = 2;
    }
    l
}

/// upstream `rgbColorMap[leds[i].value] = colors[i]`; unused slots stay black. Later LEDs win a shared slot.
pub fn by_value(values: &[u8], colours: &[Rgb]) -> Vec<Rgb> {
    let mut map = vec![Rgb { r: 0, g: 0, b: 0 }; SLOTS];
    for (v, c) in values.iter().zip(colours) {
        map[*v as usize] = *c;
    }
    map
}

/// upstream `SetLeds` colour map, from `colours_by_value` (index = LED value):
/// first packet `56 83 00 00 01 00 00 00 80 01 00 C1 00 00 00 00 FF FF FF FF 00 00 00 00` + 40 bytes,
/// then nine packets `56 83 <i> 00` + 60 bytes. Together they carry 580 bytes (193 LEDs).
pub fn colour_packets(colours_by_value: &[Rgb]) -> Vec<[u8; PACKET]> {
    let mut linear = vec![0u8; SLOTS * 3];
    for (v, c) in colours_by_value.iter().enumerate().take(SLOTS) {
        linear[v * 3] = c.r;
        linear[v * 3 + 1] = c.g;
        linear[v * 3 + 2] = c.b;
    }
    let header: [u8; 24] = [
        0x56, 0x83, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x80, 0x01, 0x00, LEDS_SENT, 0x00, 0x00,
        0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00,
    ];
    let mut first = header.to_vec();
    first.extend_from_slice(&linear[0..40]);
    let mut out = vec![packet(&first)];
    for i in 1..10u8 {
        let start = 40 + (i as usize - 1) * 60;
        let mut data = vec![0x56, 0x83, i, 0x00];
        data.extend_from_slice(&linear[start..start + 60]);
        out.push(packet(&data));
    }
    out
}
