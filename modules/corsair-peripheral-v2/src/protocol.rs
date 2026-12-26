// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair V2 wire framing, ported from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac:
//!
//! * `CorsairPeripheralV2Controller.h`  (command, light-control and size constants)
//! * `CorsairPeripheralV2Controller.cpp` (`GetAddress`, `StartTransaction`,
//!   `StopTransaction`, `SetRenderMode`, `LightingControl`, `SetLEDs`)
//! * `CorsairPeripheralV2HardwareController.cpp` (`SetLedsDirectColourBlocks`,
//!   `SetLedsDirectTriplets`)
//!
//! Every expected byte in the tests is derived by hand from those functions,
//! not from this code. Nothing here opens a device or claims support.

/// Size of one HID write (`CORSAIR_V2_WRITE_SIZE`). Byte 0 is the report id.
pub const WRITE_SIZE: usize = 65;
/// Wired write command id (`CORSAIR_V2_WRITE_WIRED_ID`).
pub const WRITE_WIRED_ID: u8 = 8;
/// Wireless write command id (`CORSAIR_V2_WRITE_WIRELESS_ID`).
pub const WRITE_WIRELESS_ID: u8 = 9;
/// Light control endpoint 1 (`CORSAIR_V2_LIGHT_CTRL1`).
pub const LIGHT_CTRL1: u8 = 1;
/// Light control endpoint 2 (`CORSAIR_V2_LIGHT_CTRL2`).
pub const LIGHT_CTRL2: u8 = 34;
/// Value id used by `SetRenderMode` (`CORSAIR_V2_VALUE_MODE`).
pub const VALUE_MODE: u8 = 3;
/// Mode value for direct colour (`CORSAIR_V2_MODE_DIRECT`).
pub const MODE_DIRECT: u16 = 0x0012;
/// Hardware render mode (`CORSAIR_V2_MODE_HW`), restored on shutdown.
pub const RENDER_MODE_HW: u8 = 0x01;
/// Software render mode (`CORSAIR_V2_MODE_SW`).
pub const RENDER_MODE_SW: u8 = 0x02;
/// Offset of the first colour byte in triplet mode (`CORSAIR_V2HW_DATA_OFFSET`).
pub const HW_DATA_OFFSET: usize = 2;

/// Command bytes (`corsair_v2_cmd`).
pub const CMD_SET: u8 = 0x01;
pub const CMD_GET: u8 = 0x02;
pub const CMD_STOP_TX: u8 = 0x05;
pub const CMD_BLK_W1: u8 = 0x06;
pub const CMD_BLK_WN: u8 = 0x07;
pub const CMD_START_TX: u8 = 0x0D;
/// Asks whether a handle is open; not used by OpenRGB (`docs/PROTOCOLS.md`).
pub const CMD_CHECK_HANDLE: u8 = 0x09;
/// Keepalive; not used by OpenRGB (`docs/PROTOCOLS.md`).
pub const CMD_PING: u8 = 0x12;

/// Address used by `LightingControl(0x5F)` in the hardware controller constructor.
pub const ADDR_LIGHTING_HW: u8 = 0x5F;

/// One 65-byte HID write.
pub type Packet = [u8; WRITE_SIZE];

fn packet(write_cmd: u8, cmd: u8, opt: u8) -> Packet {
    let mut p = [0u8; WRITE_SIZE];
    p[1] = write_cmd;
    p[2] = cmd;
    p[3] = opt;
    p
}

/// `GetAddress(address)` request (`CMD_GET`, the address in byte 3).
pub fn get_address(write_cmd: u8, address: u8) -> Packet {
    packet(write_cmd, CMD_GET, address)
}

/// `SetRenderMode(mode)`: sets the device to software (`RENDER_MODE_SW`) or hardware mode.
pub fn set_render_mode(write_cmd: u8, mode: u8) -> Packet {
    let mut p = packet(write_cmd, CMD_SET, VALUE_MODE);
    p[5] = mode;
    p
}

/// `LightingControl(opt1)`: the GET request whose option is the lighting register.
pub fn lighting_control(write_cmd: u8, opt1: u8) -> Packet {
    let mut p = packet(write_cmd, CMD_GET, opt1);
    p[5] = 0x00;
    p
}

/// `StartTransaction(opt1)`: byte 4 is the active light control endpoint.
pub fn start_transaction(write_cmd: u8, opt1: u8, light_ctrl: u8) -> Packet {
    let mut p = packet(write_cmd, CMD_START_TX, opt1);
    p[4] = light_ctrl;
    p
}

/// `StopTransaction(opt1)`: fixed byte 3 = 0x01, byte 4 = opt1.
pub fn stop_transaction(write_cmd: u8, opt1: u8) -> Packet {
    let mut p = packet(write_cmd, CMD_STOP_TX, 0x01);
    p[4] = opt1;
    p
}

pub fn check_handle(write_cmd: u8, handle: u8) -> Packet {
    packet(write_cmd, CMD_CHECK_HANDLE, handle)
}

pub fn ping(write_cmd: u8) -> Packet {
    packet(write_cmd, CMD_PING, 0)
}

/// `SetLEDs(data)`: the transaction framing for a block of colour bytes.
///
/// Sequence: start transaction (opt 0, endpoint `light_ctrl`), first block packet
/// (`CMD_BLK_W1`, length little-endian in bytes 4-5, up to 57 data bytes at 8),
/// continuation packets (`CMD_BLK_WN`, up to 61 data bytes at 4, the last one
/// zero-padded to 65 bytes), then stop transaction (opt 0).
pub fn set_leds(write_cmd: u8, light_ctrl: u8, data: &[u8]) -> Vec<Packet> {
    let mut out = vec![start_transaction(write_cmd, 0, light_ctrl)];
    out.extend(block_packets(write_cmd, data));
    out.push(stop_transaction(write_cmd, 0));
    out
}

/// The colour packets of `SetLEDs`, without the transaction around them.
pub fn block_packets(write_cmd: u8, data: &[u8]) -> Vec<Packet> {
    let len = data.len();
    let mut first = packet(write_cmd, CMD_BLK_W1, 0);
    first[4] = (len & 0xFF) as u8;
    first[5] = (len >> 8) as u8;
    let n1 = len.min(WRITE_SIZE - 8);
    first[8..8 + n1].copy_from_slice(&data[..n1]);
    let mut out = vec![first];

    let mut index = n1;
    while index < len {
        let mut p = packet(write_cmd, CMD_BLK_WN, 0);
        let n = (len - index).min(WRITE_SIZE - 4);
        p[4..4 + n].copy_from_slice(&data[index..index + n]);
        out.push(p);
        index += n;
    }
    out
}

/// `SetLedsDirectColourBlocks`: all reds, then all greens, then all blues.
/// Used when `light_ctrl == LIGHT_CTRL1`.
pub fn colour_blocks(colors: &[[u8; 3]]) -> Vec<u8> {
    let count = colors.len();
    let mut buf = vec![0u8; count * 3];
    for (i, c) in colors.iter().enumerate() {
        buf[i] = c[0];
        buf[i + count] = c[1];
        buf[i + count * 2] = c[2];
    }
    buf
}

/// `SetLedsDirectTriplets`: a 2-byte direct mode value, then R,G,B per LED.
/// Used when `light_ctrl == LIGHT_CTRL2`.
pub fn triplets(colors: &[[u8; 3]]) -> Vec<u8> {
    let mut buf = vec![0u8; colors.len() * 3 + HW_DATA_OFFSET];
    buf[0] = (MODE_DIRECT & 0xFF) as u8;
    buf[1] = (MODE_DIRECT >> 8) as u8;
    for (i, c) in colors.iter().enumerate() {
        let idx = i * 3 + HW_DATA_OFFSET;
        buf[idx..idx + 3].copy_from_slice(c);
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_stop_transaction_bytes() {
        let s = start_transaction(WRITE_WIRED_ID, 0, LIGHT_CTRL2);
        assert_eq!(&s[..5], &[0, 8, 0x0D, 0, 34]);
        let e = stop_transaction(WRITE_WIRED_ID, 0);
        assert_eq!(&e[..5], &[0, 8, 0x05, 0x01, 0]);
    }

    #[test]
    fn render_mode_and_lighting_control_bytes() {
        let m = set_render_mode(WRITE_WIRED_ID, RENDER_MODE_SW);
        assert_eq!(&m[..6], &[0, 8, 0x01, 0x03, 0, 0x02]);
        let l = lighting_control(WRITE_WIRED_ID, ADDR_LIGHTING_HW);
        assert_eq!(&l[..6], &[0, 8, 0x02, 0x5F, 0, 0]);
    }

    #[test]
    fn get_address_request_bytes() {
        let g = get_address(WRITE_WIRELESS_ID, 0x12);
        assert_eq!(&g[..4], &[0, 9, 0x02, 0x12]);
    }

    #[test]
    fn triplets_match_upstream_layout() {
        // Two LEDs: mode 0x0012 as bytes [0x12, 0x00], then RGB at offset 2.
        let t = triplets(&[[1, 2, 3], [4, 5, 6]]);
        assert_eq!(t, vec![0x12, 0x00, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn colour_blocks_match_upstream_layout() {
        // Three LEDs: reds, greens, blues in three blocks of count bytes.
        let b = colour_blocks(&[[1, 2, 3], [4, 5, 6], [7, 8, 9]]);
        assert_eq!(b, vec![1, 4, 7, 2, 5, 8, 3, 6, 9]);
    }

    #[test]
    fn set_leds_single_packet_frame() {
        let data = triplets(&[[1, 2, 3], [4, 5, 6]]); // 8 bytes
        let pk = set_leds(WRITE_WIRED_ID, LIGHT_CTRL2, &data);
        assert_eq!(pk.len(), 3); // start, one block packet, stop
        assert_eq!(&pk[0][..5], &[0, 8, 0x0D, 0, 34]);
        // Block header: length 8 little-endian in bytes 4-5, data from byte 8.
        assert_eq!(&pk[1][..8], &[0, 8, 0x06, 0, 8, 0, 0, 0]);
        assert_eq!(&pk[1][8..16], &[0x12, 0, 1, 2, 3, 4, 5, 6]);
        assert!(pk[1][16..].iter().all(|&b| b == 0));
        assert_eq!(&pk[2][..5], &[0, 8, 0x05, 0x01, 0]);
    }

    #[test]
    fn set_leds_multi_packet_frame() {
        // 57 bytes fit in the first packet; 3 more bytes need one continuation.
        let data: Vec<u8> = (0..60u8).collect();
        let pk = set_leds(WRITE_WIRED_ID, LIGHT_CTRL1, &data);
        assert_eq!(pk.len(), 4); // start, block 1, continuation, stop
        assert_eq!(&pk[1][4..6], &[60, 0]); // length 60
        assert_eq!(&pk[1][8..65], &data[..57]);
        assert_eq!(pk[2][2], CMD_BLK_WN);
        assert_eq!(&pk[2][4..7], &[57, 58, 59]);
        assert!(pk[2][7..].iter().all(|&b| b == 0)); // zero padding to 65 bytes
    }

    #[test]
    fn set_leds_length_is_little_endian_above_255() {
        let data = vec![0u8; 300];
        let pk = set_leds(WRITE_WIRED_ID, LIGHT_CTRL1, &data);
        assert_eq!(&pk[1][4..6], &[300u32 as u8, (300u32 >> 8) as u8]); // [44, 1]
    }
}
