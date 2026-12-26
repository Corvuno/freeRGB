// SPDX-License-Identifier: GPL-2.0-or-later
// Robobloq monitor light strip, ported from OpenRGB commit bbc77470a7cba56af60989e54ba910d5ac66a3ac.
// Modified for freeRGB: brokered HID, colour only, no save command is sent; upstream
// notes that the device may store settings itself.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};

pub const MODULE_ID: &str = "robobloq";
pub const KIND: &str = "accessory";

pub struct Detector {
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

pub const DETECTORS: &[Detector] = &[Detector {
    name: "Robobloq Monitor Light Strip",
    vid: 0x1a86,
    pid: 0xfe07,
    interface: None,
    usage_page: Some(0xff00),
    usage: Some(0x01),
}];

pub fn detector(i: &InterfaceInfo) -> Option<&'static Detector> {
    DETECTORS.iter().find(|d| {
        d.vid == i.vid
            && d.pid == i.pid
            && d.interface.is_none_or(|v| v == i.interface)
            && d.usage_page.is_none_or(|v| v == i.usage_page)
            && d.usage.is_none_or(|v| v == i.usage)
    })
}

fn protocol(text: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, text)
}

#[derive(Default)]
pub struct Robobloq {
    index: u8,
    leds: usize,
}

fn capabilities(name: &str, width: usize, zones: &[(&str, usize)]) -> Capabilities {
    let count: usize = zones.iter().map(|z| z.1).sum();
    Capabilities {
        name: name.into(),
        kind: DeviceKind::Accessory,
        layout: LedLayout {
            width: width.max(1) as u16,
            height: count.div_ceil(width.max(1)).max(1) as u16,
            leds: (0..count)
                .map(|n| Led {
                    name: format!("LED {}", n + 1),
                    pos: ((n % width.max(1)) as u16, (n / width.max(1)) as u16),
                })
                .collect(),
        },
        firmware: None,
        restore: Restore::LastFrame,
        zones: zones
            .iter()
            .map(|(name, leds)| Zone {
                name: (*name).into(),
                leds: *leds,
            })
            .collect(),
    }
}

pub fn identify(i: &InterfaceInfo) -> Identification {
    let d = detector(i);
    Identification {
        supported: d.is_some(),
        model: d.map(|d| d.name.into()),
        kind: d.map(|_| DeviceKind::Accessory),
        reason: d.is_none().then(|| "no detector for this interface".into()),
    }
}
const TUPLES: usize = 34;

impl Robobloq {
    /// "RB", length, packet number, command, byte sum.
    fn command(&mut self, hid: &mut dyn Hid, body: &[u8]) -> Result<(), ModuleError> {
        let mut r = [0u8; 65];
        r[1..5].copy_from_slice(&[0x52, 0x42, body.len() as u8 + 5, self.index]);
        r[5..5 + body.len()].copy_from_slice(body);
        r[5 + body.len()] = sum(&r[1..5 + body.len()]);
        hid.write(&r)?;
        self.index = self.index.wrapping_add(1);
        Ok(())
    }
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |a, b| a.wrapping_add(*b))
}

/// "SC", big-endian length, packet number, 0x80, colour ranges, byte sum.
fn screen_reports(index: u8, payload: &[u8]) -> Vec<[u8; 65]> {
    let len = (payload.len() + 7) as u16;
    let mut data = vec![0x53, 0x43, (len >> 8) as u8, len as u8, index, 0x80];
    data.extend_from_slice(payload);
    data.push(sum(&data));
    data.chunks(64)
        .map(|chunk| {
            let mut r = [0u8; 65];
            r[1..1 + chunk.len()].copy_from_slice(chunk);
            r
        })
        .collect()
}

/// Port of `MergeRobobloqRanges`: merge neighbouring LEDs with the smallest
/// error until `tuples` ranges remain. Each is start, R, G, B, end (from 1).
fn merge(colors: &[Rgb], tuples: usize) -> Vec<u8> {
    struct Range {
        start: usize,
        end: usize,
        sum: [f64; 3],
        term: f64,
    }
    let term = |sum: [f64; 3], n: usize| sum.iter().map(|v| v * v).sum::<f64>() / n as f64;
    let mut ranges: Vec<Range> = colors
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let sum = [c.r, c.g, c.b].map(f64::from);
            Range {
                start: i + 1,
                end: i + 1,
                sum,
                term: term(sum, 1),
            }
        })
        .collect();
    while ranges.len() > tuples {
        let mut best = (f64::MAX, 0, 0.0);
        for (i, pair) in ranges.windows(2).enumerate() {
            let sum = [0, 1, 2].map(|k| pair[0].sum[k] + pair[1].sum[k]);
            let merged = term(sum, pair[1].end - pair[0].start + 1);
            let delta = pair[0].term + pair[1].term - merged;
            if delta < best.0 {
                best = (delta, i, merged);
            }
        }
        let right = ranges.remove(best.1 + 1);
        let left = &mut ranges[best.1];
        left.end = right.end;
        for (value, more) in left.sum.iter_mut().zip(right.sum) {
            *value += more;
        }
        left.term = best.2;
    }
    ranges
        .iter()
        .flat_map(|r| {
            let n = (r.end - r.start + 1) as f64;
            let [red, green, blue] = r.sum.map(|v| (v / n).round() as u8);
            [r.start as u8, red, green, blue, r.end as u8]
        })
        .collect()
}

impl Module for Robobloq {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: MODULE_ID.into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        identify(i)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let d =
            detector(i).ok_or_else(|| ModuleError::new(ErrorCode::Unsupported, "unsupported"))?;
        self.index = 2;
        let id = self.index;
        self.command(hid, &[0x82])?;
        let mut count = 0;
        for _ in 0..16 {
            let reply = hid.read(64, 1000)?;
            if reply.is_empty() {
                break;
            }
            if reply.len() >= 24 && reply[3] == id {
                count = usize::from(reply[11]);
                break;
            }
        }
        if count == 0 {
            return Err(protocol("the strip did not report its LED count"));
        }
        self.leds = count;
        self.command(hid, &[0x87, 0xff])?;
        Ok(capabilities(d.name, count, &[("Light Strip", count)]))
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.leds == 0 || colors.len() != self.leds {
            return Err(protocol("wrong number of colours"));
        }
        for report in screen_reports(self.index, &merge(colors, TUPLES)) {
            hid.write(&report)?;
            hid.delay_ms(1)?;
        }
        self.index = self.index.wrapping_add(1);
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
