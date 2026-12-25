// SPDX-License-Identifier: GPL-2.0-or-later
use crate::tables::{COLOUR_MODE_DATA, SPEED_MODE_DATA};
use freergb_core::Rgb;

/// upstream `unsigned char buffer[0x41]`.
pub const PACKET: usize = 65;
/// upstream `CM_INTERRUPT_TIMEOUT`, in ms. Upstream's status read is blocking; see PROVENANCE.md.
pub const TIMEOUT_MS: i32 = 250;
/// upstream `CM_MP750_MODE_BREATHING`: modes above it are the random colour modes.
pub const MODE_BREATHING: u8 = 3;
/// upstream `CM_MP750_MODE_STATIC`: direct colours need it, as the other modes ignore or animate them.
pub const MODE_STATIC: u8 = 1;
/// upstream `MP750_SPEED_NORMAL` and `MP750_SPEED_FASTEST`.
pub const SPEED_NORMAL: usize = 4;
pub const SPEED_FASTEST: usize = 8;
/// upstream `CM_MP750_MODE_COLOR_CYCLE`, used when the status read fails.
pub const MODE_COLOR_CYCLE: u8 = 4;

/// upstream `GetStatus`: `00 07`, then the reply.
pub fn status_request() -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1] = 0x07;
    b
}

#[derive(Debug, PartialEq, Eq)]
pub struct Status {
    pub mode: u8,
    pub colour: Rgb,
    pub speed: usize,
}

/// upstream `GetStatus` reply handling. `None` when the reply is not `80 05`.
pub fn parse_status(reply: &[u8]) -> Option<Status> {
    if reply.len() < 7 || reply[0] != 0x80 || reply[1] != 0x05 {
        return None;
    }
    // upstream loop: speed is the last index i with SPEED[i] >= reply[6], capped at FASTEST.
    // The cap is checked before the table read, so this never reads past the table.
    let mut speed = 0;
    let mut i = 0;
    while i <= SPEED_FASTEST && SPEED_MODE_DATA[i] >= reply[6] {
        speed = i;
        i += 1;
    }
    Some(Status {
        mode: reply[2],
        colour: Rgb {
            r: reply[3],
            g: reply[4],
            b: reply[5],
        },
        speed,
    })
}

/// upstream `SendUpdate`: mode row, then the colour and speed, or the speed alone for the random modes.
pub fn update(mode: u8, speed: usize, colour: Rgb) -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    let row = COLOUR_MODE_DATA[mode as usize];
    for (i, v) in row.iter().enumerate() {
        b[i + 1] = *v;
    }
    if mode > MODE_BREATHING {
        b[3] = SPEED_MODE_DATA[speed];
    } else {
        b[3] = colour.r;
        b[4] = colour.g;
        b[5] = colour.b;
        b[6] = SPEED_MODE_DATA[speed];
    }
    b
}
