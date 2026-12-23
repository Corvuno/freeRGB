// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;

pub const PACKET_LEN: usize = 65;
/// upstream `cm_argb_port_index_to_id`: ARGB ports 0..=3 map to header ids 1, 2, 4, 8.
pub const PORT_ID: [u8; 4] = [0x01, 0x02, 0x04, 0x08];
pub const PORTS: usize = 4;
/// Upstream `CMARGBController` sets `leds_max = 48` for each ARGB port.
pub const MAX_LEDS_PER_PORT: usize = 48;

/// upstream `SetPortMode` with mode `CM_ARGB_MODE_DIRECT`: `0x80, 0x01, 0x01, 0x02` and zone 2.
pub fn enable_direct() -> [u8; PACKET_LEN] {
    let mut p = [0u8; PACKET_LEN];
    p[1] = 0x80;
    p[2] = 0x01;
    p[3] = 0x01;
    p[4] = 0x02;
    p
}

/// upstream `SetPortLEDCount`: `0x80, 0x0D, 0x02`, zone = port id, count in byte 5, colour index 1.
pub fn led_count(port: usize, count: u8) -> [u8; PACKET_LEN] {
    let mut p = [0u8; PACKET_LEN];
    p[1] = 0x80;
    p[2] = 0x0D;
    p[3] = 0x02;
    p[4] = PORT_ID[port];
    p[5] = count;
    p[6] = 1;
    p
}

/// upstream `SetPortLEDsDirect`. The first packet carries `[report, 0x07, port, count]`
/// and 60 colour bytes. Later packets carry `[report, colour bytes...]` with 63 colour bytes.
/// The last packet has 0x80 added to its report counter.
pub fn direct_frame(port: usize, colors: &[Rgb]) -> Vec<[u8; PACKET_LEN]> {
    let mut data: Vec<u8> = Vec::with_capacity(colors.len() * 3);
    for c in colors {
        data.push(c.r);
        data.push(c.g);
        data.push(c.b);
    }
    let mut out = Vec::new();
    if data.is_empty() {
        return out;
    }
    let mut idx = 0usize;
    let mut counter = 0u8;
    while idx < data.len() {
        let mut p = [0u8; PACKET_LEN];
        p[1] = counter;
        let mut pos = if counter == 0 {
            p[2] = 0x07;
            p[3] = port as u8;
            p[4] = colors.len() as u8;
            5
        } else {
            2
        };
        while pos < PACKET_LEN && idx < data.len() {
            p[pos] = data[idx];
            pos += 1;
            idx += 1;
        }
        if idx == data.len() {
            p[1] = p[1].wrapping_add(0x80);
        }
        out.push(p);
        counter = counter.wrapping_add(1);
    }
    out
}
