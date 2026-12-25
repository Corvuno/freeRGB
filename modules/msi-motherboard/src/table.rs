// SPDX-License-Identifier: GPL-2.0-or-later
use crate::devices_table::{BOARDS_162, BOARDS_185, DETECTORS};
use freergb_module_api::{DeviceKind, Identification, InterfaceInfo};

#[derive(Debug)]
pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
}

/// upstream: `mystic_light_162_config`. Zones are `MSI_ZONE` values.
#[derive(Debug, PartialEq)]
pub struct Board162 {
    pub pid: u16,
    pub onboard: usize,
    pub zones: &'static [u8],
}

/// upstream: `DIRECT_MODE`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direct {
    Disabled,
    PerLed,
    ZoneBased,
}

/// upstream: `mystic_light_185_config`
#[derive(Debug, PartialEq)]
pub struct Board185 {
    pub pid: u16,
    pub onboard: usize,
    pub pipe1: usize,
    pub pipe2: usize,
    pub jrgbs: usize,
    pub zones: &'static [u8],
    pub direct: Direct,
    pub min_firmware: u8,
}

/// Boards that share this ID carry their real product ID in the serial number.
pub const COMMON_VID: u16 = 0x0DB0;
/// The only board upstream added the 112-byte controller for (commit c1dc0fdf).
pub const PID_112: u16 = 0x7B16;

/// Protocol of one board. The board must answer with exactly this layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Board {
    Bytes112,
    Bytes162(&'static Board162),
    Bytes185(&'static Board185),
}

/// Looks up a board by its product ID, or says why it stays locked.
pub fn board(pid: u16) -> Result<Board, &'static str> {
    if pid == PID_112 {
        return Ok(Board::Bytes112);
    }
    if let Some(b) = BOARDS_162.iter().find(|b| b.pid == pid) {
        return Ok(Board::Bytes162(b));
    }
    match BOARDS_185.iter().find(|b| b.pid == pid) {
        Some(b) if b.direct == Direct::Disabled => {
            Err("OpenRGB switches direct colours off for this board")
        }
        // upstream: Update() sends nothing in per-LED mode without one of the
        // zones J_RAINBOW_1..3, J_CORSAIR or ON_BOARD_LED_0
        Some(b)
            if b.direct == Direct::PerLed && !b.zones.iter().any(|z| matches!(z, 8..=11 | 13)) =>
        {
            Err("OpenRGB sends no direct colours to this board")
        }
        Some(b) => Ok(Board::Bytes185(b)),
        None => Err("the zones of this board are not known"),
    }
}

pub fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid && d.pid == i.pid && d.usage_page == i.usage_page && d.usage == i.usage
    })
}

/// Why a detector row stays locked; `None` when it is supported. The common ID
/// is accepted here and decided by the serial number in `probe()`.
pub fn locked(d: &Detector) -> Option<&'static str> {
    if d.vid != COMMON_VID {
        board(d.pid).err()
    } else if d.usage_page != 0x0001 {
        Some("the 761-byte protocol is not supported")
    } else {
        None
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    let reason = match d {
        Some(d) => locked(d),
        None => Some("no MSI Mystic Light HID detector for this interface"),
    };
    Identification {
        supported: reason.is_none(),
        model: d.map(|d| d.name.to_owned()),
        kind: d.map(|_| DeviceKind::LightingController),
        reason: reason.map(Into::into),
    }
}
