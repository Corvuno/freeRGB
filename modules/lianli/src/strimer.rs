// SPDX-License-Identifier: GPL-2.0-or-later
//! `LianLiStrimerLConnectController`: direct colours. Upstream has no save
//! command for this device and none is sent.
use freergb_core::Rgb;
use freergb_module_api::InterfaceInfo;

/// `STRIMERLCONNECT_PACKET_SIZE`, report id E0 included.
const SIZE: usize = 255;
/// Six 20 LED strips on the 24 pin cable, six 27 LED strips on the GPU cable.
pub const STRIPS: [usize; 12] = [20, 20, 20, 20, 20, 20, 27, 27, 27, 27, 27, 27];
/// Upstream commits at most every 90 ms.
pub const INTERVAL_MS: u128 = 90;

pub fn matches(i: &InterfaceInfo) -> bool {
    (i.vid, i.pid, i.interface, i.usage_page, i.usage) == (0x0cf2, 0xa200, 1, 0xff72, 0xa1)
}

fn packet(head: &[u8]) -> Vec<u8> {
    let mut p = vec![0; SIZE];
    p[0] = 0xe0;
    p[1..1 + head.len()].copy_from_slice(head);
    p
}

/// Colours and direct mode per strip, then one apply. `colors` holds all strips.
pub fn frame(colors: &[Rgb]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = colors;
    for (strip, &count) in STRIPS.iter().enumerate() {
        let (now, later) = rest.split_at(count.min(rest.len()));
        rest = later;
        let mut colour = packet(&[0x30 | strip as u8]);
        for (slot, c) in colour[2..].as_chunks_mut::<3>().0.iter_mut().zip(now) {
            *slot = [c.r, c.b, c.g];
        }
        out.push(colour);
        // Direct mode, normal speed, default direction, full brightness.
        out.push(packet(&[0x10 | strip as u8, 0x01, 0x00, 0x01, 0x00]));
    }
    out.push(packet(&[0x2c, 0x0f, 0xff]));
    out
}
