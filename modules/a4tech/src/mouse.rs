// SPDX-License-Identifier: GPL-2.0-or-later
//! Bloody mouse and mousemat layouts, copied from OpenRGB
//! `RGBController_BloodyMouse.cpp` (bbc77470a7cba56af60989e54ba910d5ac66a3ac).
//! Each entry is a zone name and its per-LED packet indices, in upstream order.
//! The packet byte for LED `index` is `3 * index + 8` (`BloodyMouseController::SetLedsDirect`).

/// Zone name and packet indices in upstream order.
pub type Zone = (&'static str, &'static [u8]);

/// `w60_pro` (BLOODY_W60_PRO_PID).
pub const W60_PRO: &[Zone] = &[
    ("Scroll Wheel", &[14]),
    ("Mid Line", &[0, 1, 2, 9, 3, 4, 5, 6]),
    ("Logo", &[10]),
    ("Rear", &[8, 7, 13, 12, 11]),
];

/// `w90_max` (BLOODY_W70_MAX_PID, BLOODY_W90_MAX_PID, BLOODY_W90_PRO_PID).
pub const W90_MAX: &[Zone] = &[
    ("Scroll Wheel", &[14]),
    ("Logo", &[7]),
    ("Rear", &[13, 12, 11, 10, 9, 8, 6, 5, 4, 3, 2, 1, 0]),
];

/// `mp_50rs` (BLOODY_MP_50RS_PID).
pub const MP_50RS: &[Zone] = &[("Mouse Pad", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9])];

/// Layout for a mouse or mousemat PID, or `None` when upstream has no layout for it.
pub fn layout(pid: u16) -> Option<&'static [Zone]> {
    match pid {
        0x37ea => Some(W60_PRO),
        0x79ef | 0x3666 | 0x39b6 => Some(W90_MAX),
        0xfa60 => Some(MP_50RS),
        _ => None,
    }
}

/// LED count of a layout, in the order the colours arrive.
pub fn led_count(zones: &[Zone]) -> usize {
    zones.iter().map(|(_, idx)| idx.len()).sum()
}

/// The LED index of each colour slot, flattened in zone order.
pub fn led_indices(zones: &[Zone]) -> Vec<u8> {
    zones
        .iter()
        .flat_map(|(_, idx)| idx.iter().copied())
        .collect()
}
