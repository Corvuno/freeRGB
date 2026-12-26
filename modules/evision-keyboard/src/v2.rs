// SPDX-License-Identifier: GPL-2.0-or-later
//! EVision V2 dynamic colours, ported from OpenRGB `EVisionV2KeyboardController`
//! (`Query`, `Read`, `Write`, `SetLedsDirect`, `RefreshLedDirect`,
//! `EndLedsDirect`). No configuration or custom-colour write is ever sent, so
//! nothing is stored on the keyboard.
use crate::report;
use crate::v2_layout::Key;
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{ErrorCode, ModuleError};

const READ_CAPABILITIES: u8 = 0x03;
pub const SEND_DYNAMIC_COLORS: u8 = 0x12;
pub const END_DYNAMIC_COLORS: u8 = 0x13;
/// Payload bytes per report.
const CHUNK: usize = 56;
/// Upstream blocks on the reply.
const TIMEOUT_MS: i32 = 250;
/// Reports of another ID that may arrive before the reply.
const MAX_OTHER_REPORTS: usize = 8;

fn err(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

/// One `Query`: write, read the matching reply, return its payload.
fn query(hid: &mut dyn Hid, request: [u8; 64]) -> Result<Vec<u8>, ModuleError> {
    hid.write(&request)?;
    for _ in 0..MAX_OTHER_REPORTS {
        let reply = hid.read(64, TIMEOUT_MS)?;
        if reply.is_empty() {
            return Err(err("the EVision keyboard did not answer"));
        }
        if reply.first() != Some(&4) {
            continue;
        }
        // Checksum, command and offset are echoed; byte 7 is the status.
        let echoed = reply.len() == 64
            && reply[1..4] == request[1..4]
            && reply[5..7] == request[5..7]
            && reply[7] == 0;
        let size = usize::from(reply.get(4).copied().unwrap_or(0));
        return if echoed && size <= CHUNK {
            Ok(reply[8..8 + size].to_vec())
        } else {
            Err(err("unexpected EVision reply"))
        };
    }
    Err(err("the EVision keyboard did not answer"))
}

/// The size of the colour map, from the capability block.
pub fn map_size(hid: &mut dyn Hid) -> Result<usize, ModuleError> {
    let caps = query(hid, request(READ_CAPABILITIES, 0, 7, &[]))?;
    // Upstream refuses only when both magic bytes are wrong.
    if caps.len() < 7 || (caps[0] != 0xAA && caps[1] != 0x55) {
        return Err(err("not an EVision V2 capability block"));
    }
    Ok(usize::from(caps[5]))
}

/// `size` is what byte 4 announces; a read request carries no data.
pub fn request(command: u8, offset: u16, size: u8, data: &[u8]) -> [u8; 64] {
    let mut p = [0; 64];
    p[0] = 4;
    p[3] = command;
    p[4] = size;
    p[5] = offset as u8;
    p[6] = (offset >> 8) as u8;
    p[8..8 + data.len()].copy_from_slice(data);
    report::checksum(p)
}

pub fn send_colors(
    hid: &mut dyn Hid,
    keys: &[Key],
    map_size: usize,
    colors: &[Rgb],
) -> Result<(), ModuleError> {
    let mut buffer = vec![0u8; 3 * map_size];
    for (&(slot, ..), c) in keys.iter().zip(colors) {
        let at = usize::from(slot) * 3;
        buffer[at..at + 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    for (n, chunk) in buffer.chunks(CHUNK).enumerate() {
        let request = request(
            SEND_DYNAMIC_COLORS,
            (n * CHUNK) as u16,
            chunk.len() as u8,
            chunk,
        );
        if query(hid, request)?.is_empty() {
            return Err(err("the EVision keyboard refused the colours"));
        }
    }
    Ok(())
}

/// `RefreshLedDirect`: one zero byte in the first blank slot (6).
pub fn refresh(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    query(hid, request(SEND_DYNAMIC_COLORS, 6 * 3, 1, &[])).map(drop)
}

/// `EndLedsDirect`
pub fn end(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    query(hid, request(END_DYNAMIC_COLORS, 0, 0, &[])).map(drop)
}
