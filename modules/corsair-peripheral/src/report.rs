// SPDX-License-Identifier: GPL-2.0-or-later
pub const REPORT_LEN: usize = 65;
pub fn lighting_control_header_bytes(device_type_byte: u8) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x07;
    p[2] = 0x05;
    p[3] = 0x02;
    p[5] = device_type_byte;
    p
}
/// `07 04`: software (02) or hardware (01) control of the special buttons.
pub fn special_function(software: bool) -> [u8; REPORT_LEN] {
    let mut p = [0u8; REPORT_LEN];
    p[1..4].copy_from_slice(&[0x07, 0x04, if software { 2 } else { 1 }]);
    p
}
pub fn mouse_direct(colors: &[freergb_core::Rgb]) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x07;
    p[2] = 0x22;
    p[3] = colors.len().min(15) as u8;
    p[4] = 0;
    for (i, c) in colors.iter().enumerate().take(15) {
        p[i * 4 + 5] = i as u8;
        p[i * 4 + 6] = c.r;
        p[i * 4 + 7] = c.g;
        p[i * 4 + 8] = c.b;
    }
    p
}
pub fn mousemat_direct(colors: &[freergb_core::Rgb]) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x07;
    p[2] = 0x22;
    p[3] = colors.len().min(15) as u8;
    p[4] = 0;
    for (i, c) in colors.iter().enumerate().take(15) {
        p[i * 3 + 5] = c.r;
        p[i * 3 + 6] = c.g;
        p[i * 3 + 7] = c.b;
    }
    p
}
pub fn stand_direct(colors: &[freergb_core::Rgb]) -> Vec<u8> {
    let remap = [0usize, 1, 2, 3, 5, 6, 7, 8, 4];
    let mut remapped = [[0u8; 3]; 9];
    for (i, c) in colors.iter().enumerate().take(9) {
        let s = remap[i];
        remapped[s][0] = c.r;
        remapped[s][1] = c.g;
        remapped[s][2] = c.b;
    }
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x07;
    p[2] = 0x22;
    p[3] = colors.len().min(9) as u8;
    p[4] = 0;
    for (i, rgb) in remapped.iter().enumerate().take(colors.len().min(9)) {
        p[i * 3 + 5] = rgb[0];
        p[i * 3 + 6] = rgb[1];
        p[i * 3 + 7] = rgb[2];
    }
    p
}
fn stream_packet(packet_id: u8, sz: u8, data: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x7F;
    p[2] = packet_id;
    p[3] = sz;
    p[4] = 0;
    if sz as usize <= data.len() && 5 + sz as usize <= p.len() {
        p[5..5 + sz as usize].copy_from_slice(&data[..sz as usize]);
    }
    p
}

fn submit(channel: u8, packet_count: u8, finish: u8) -> Vec<u8> {
    let mut p = vec![0u8; REPORT_LEN];
    p[0] = 0;
    p[1] = 0x07;
    p[2] = 0x28;
    p[3] = channel;
    p[4] = packet_count;
    p[5] = finish;
    p
}
pub fn keyboard(colors: &[freergb_core::Rgb], layout: &crate::layouts::Layout) -> Vec<Vec<u8>> {
    let mut banks = [[0u8; 168]; 3];
    for (c, &key) in colors.iter().zip(layout.keys) {
        banks[0][key as usize] = c.r;
        banks[1][key as usize] = c.g;
        banks[2][key as usize] = c.b;
    }
    let mut out = Vec::new();
    for (channel, bank) in (1u8..).zip(&banks) {
        out.push(stream_packet(1, 60, &bank[..60]));
        out.push(stream_packet(2, 60, &bank[60..120]));
        out.push(stream_packet(3, layout.tail, &bank[120..]));
        // The last channel carries the "finished" value 2.
        out.push(submit(channel, 3, if channel == 3 { 2 } else { 1 }));
    }
    out
}
