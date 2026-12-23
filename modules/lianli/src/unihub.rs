// SPDX-License-Identifier: GPL-2.0-or-later
//! Uni Hub AL, SL V2 / AL V2 and SL Infinity: static colours per LED, from
//! `LianLiUniHub{AL,SLV2,SLInfinity}Controller::SetChannelLEDs`. Only lighting
//! packets are sent; fan speeds are never touched. The SL hub is not ported,
//! its upstream source is GPL-2.0-only.
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{InterfaceInfo, ModuleError};
use std::time::Duration;

/// `UNIHUB_*_TRANSACTION_ID`, the first byte of every packet.
const ID: u8 = 0xe0;
/// Upstream pauses this long after every packet.
const PACE: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hub {
    Al,
    SlV2,
    SlInfinity,
}

impl Hub {
    pub fn of(i: &InterfaceInfo) -> Option<Self> {
        if i.vid != 0x0cf2 || i.interface != 1 || i.usage_page != 0xff72 || i.usage != 0xa1 {
            return None;
        }
        match i.pid {
            0xa101 => Some(Self::Al),
            0xa103..=0xa105 => Some(Self::SlV2),
            0xa102 => Some(Self::SlInfinity),
            _ => None,
        }
    }
    pub fn channels(self) -> usize {
        if self == Self::SlInfinity {
            8
        } else {
            4
        }
    }
    pub fn leds_per_fan(self) -> usize {
        if self == Self::Al {
            20
        } else {
            16
        }
    }
    pub fn max_fans(self) -> usize {
        if self == Self::Al {
            4
        } else {
            6
        }
    }
}

/// The hub's LED limiter, then the wire order red, blue, green.
fn wire(hub: Hub, c: Rgb) -> [u8; 3] {
    if hub == Hub::Al {
        let c = if c.r > 153 && c.r == c.g && c.r == c.b {
            Rgb {
                r: 153,
                g: 153,
                b: 153,
            }
        } else {
            c
        };
        return [c.r, c.b, c.g];
    }
    let sum = u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
    let scale = |v: u8| match sum {
        0..=460 => v,
        _ => (u32::from(v) * 460 / sum) as u8,
    };
    [scale(c.r), scale(c.b), scale(c.g)]
}

fn packet(length: usize, head: &[u8], data: &[u8]) -> Vec<u8> {
    let mut p = vec![0; length];
    p[..head.len()].copy_from_slice(head);
    p[head.len()..head.len() + data.len()].copy_from_slice(data);
    p
}

/// Start, colour data and commit (static, slowest, left to right, full
/// brightness) for one channel; the AL sends fan and edge LEDs separately.
pub fn channel_packets(hub: Hub, channel: u8, colors: &[Rgb]) -> Vec<Vec<u8>> {
    let fans = (colors.len() / hub.leds_per_fan()) as u8;
    if fans == 0 {
        return Vec::new();
    }
    let data = |part: &dyn Fn(usize) -> bool| -> Vec<u8> {
        colors
            .iter()
            .enumerate()
            .filter(|(n, _)| part(n % hub.leds_per_fan()))
            .flat_map(|(_, &c)| wire(hub, c))
            .collect()
    };
    let commit = |length, target| packet(length, &[ID, 0x10 + target, 0x01, 0x02, 0, 0], &[]);
    match hub {
        Hub::Al => [data(&|n| n < 8), data(&|n| n >= 8)]
            .iter()
            .zip(0..)
            .flat_map(|(part, edge)| {
                let target = channel * 2 + edge;
                [
                    packet(65, &[ID, 0x10, 0x40, channel + 1, fans], &[]),
                    packet(146, &[ID, 0x30 + target], part),
                    commit(65, target),
                ]
            })
            .collect(),
        Hub::SlV2 => vec![
            packet(353, &[ID, 0x10, 0x60, (channel << 4) + fans], &[]),
            packet(353, &[ID, 0x30 + channel], &data(&|_| true)),
            commit(353, channel),
        ],
        // Two channels share a fan group; upstream always announces four fans.
        Hub::SlInfinity => vec![
            packet(65, &[ID, 0x10, 0x60, 1 + channel / 2, 4], &[]),
            packet(353, &[ID, 0x30 + channel], &data(&|_| true)),
            commit(65, channel),
        ],
    }
}

/// Sends a whole frame, `counts` LEDs per channel.
pub fn send(
    hub: Hub,
    counts: &[usize],
    colors: &[Rgb],
    hid: &mut dyn Hid,
) -> Result<(), ModuleError> {
    let mut rest = colors;
    for (channel, &count) in counts.iter().enumerate() {
        let (now, later) = rest.split_at(count);
        rest = later;
        for p in channel_packets(hub, channel as u8, now) {
            hid.write(&p)?;
            std::thread::sleep(PACE);
        }
    }
    Ok(())
}
