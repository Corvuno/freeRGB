// SPDX-License-Identifier: GPL-2.0-or-later
use crate::table::Model;
use freergb_core::Rgb;

/// upstream `CM_MM_PACKET_SIZE`.
pub const PACKET: usize = 65;
/// upstream `CM_MM_INTERRUPT_TIMEOUT`, in ms.
pub const TIMEOUT_MS: i32 = 250;

/// upstream `SendInitPacket`: `00 41 80`, no payload. The device replies; the reply is read and ignored.
pub fn init() -> [u8; PACKET] {
    let mut b = [0u8; PACKET];
    b[1] = 0x41;
    b[2] = 0x80;
    b
}

/// Byte positions (buffer indices) of the wheel, buttons and logo colours, as upstream
/// `CMMMController` sets `wheel_bytes`, `buttons_bytes` and `logo_bytes`.
pub struct Positions {
    pub wheel: [usize; 3],
    pub buttons: [usize; 3],
    pub logo: [usize; 3],
}

pub fn positions(model: Model) -> Positions {
    const MODE: usize = 5;
    const SPEED: usize = 6;
    const NFI_1: usize = 7;
    const NFI_2: usize = 8;
    const NFI_3: usize = 9;
    const BRIGHTNESS: usize = 10;
    const RED: usize = 11;
    const GREEN: usize = 12;
    const BLUE: usize = 13;
    let logo = [NFI_2, NFI_3, BRIGHTNESS];
    match model {
        Model::Mm530 => Positions {
            buttons: [MODE, SPEED, NFI_1],
            wheel: [RED, GREEN, BLUE],
            logo,
        },
        Model::Mm7xx => Positions {
            buttons: [RED, GREEN, BLUE],
            wheel: [MODE, SPEED, NFI_1],
            logo,
        },
        // MM711 has no buttons; upstream leaves the RGB bytes at zero, as a black buttons write does
        Model::Mm711 => Positions {
            buttons: [RED, GREEN, BLUE],
            wheel: [MODE, SPEED, NFI_1],
            logo,
        },
    }
}

/// upstream `SetLedsDirect`: `00 51 A8 00 00`, then the three colours at their positions.
pub fn direct(model: Model, wheel: Rgb, buttons: Rgb, logo: Rgb) -> [u8; PACKET] {
    let p = positions(model);
    let mut b = [0u8; PACKET];
    b[1] = 0x51;
    b[2] = 0xA8;
    for (pos, c) in [(p.buttons, buttons), (p.logo, logo), (p.wheel, wheel)] {
        b[pos[0]] = c.r;
        b[pos[1]] = c.g;
        b[pos[2]] = c.b;
    }
    b
}
