// SPDX-License-Identifier: GPL-2.0-or-later
//! Realtime colour path of `CMARGBGen2A1controller`. Only reads, the realtime
//! switch and realtime frames are sent; nothing that changes stored settings.
use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use std::thread::sleep;
use std::time::{Duration, Instant};

pub const MODULE_ID: &str = "coolermaster-argb-gen2";
pub const VID: u16 = 0x2516;
/// Product, name, number of ARGB outputs.
pub const DEVICES: [(u16, &str, u8); 3] = [
    (0x0173, "Cooler Master ARGB Gen 2 A1", 3),
    (0x01c9, "Cooler Master ARGB Gen 2 A1 V2", 3),
    (0x01cb, "Cooler Master ARGB Gen 2 A1 Mini", 1),
];
const PACKET: usize = 65;
const MAX_LEDS: usize = 60;
const PAGE: u8 = 0x80;
const READ: u8 = 0x01;
const WRITE: u8 = 0x02;
const RESPONSE: u8 = 0x03;
const CMD_REALTIME_MODE: u8 = 0x01;
const CMD_GEN1_GEOMETRY: u8 = 0x06;
const CMD_GEN2_TOPOLOGY: u8 = 0x07;
const CMD_REALTIME_RGB: u8 = 0x09;
const CMD_GENERATION: u8 = 0x0b;
const TIMEOUT: Duration = Duration::from_millis(150);
/// Upstream sends each target once per 40 ms.
const PERIOD: Duration = Duration::from_millis(40);

#[derive(Clone, Copy)]
pub struct Target {
    pub outer: u8,
    pub sub: u8,
    pub leds: usize,
}

#[derive(Default)]
pub struct Gen2 {
    targets: Vec<Target>,
    realtime: bool,
    last: Option<Instant>,
}

fn err(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

fn entry(i: &InterfaceInfo) -> Option<(u16, &'static str, u8)> {
    DEVICES
        .iter()
        .copied()
        .find(|d| (i.vid, i.pid, i.interface, i.usage_page, i.usage) == (VID, d.0, 1, 0xff01, 1))
}

/// Writes a command and waits for its reply, which must repeat `echo`.
fn command(
    hid: &mut dyn Hid,
    command: u8,
    operation: u8,
    payload: &[u8],
    echo: &[u8],
) -> Result<Vec<u8>, ModuleError> {
    // Drop replies left over from an earlier exchange.
    for _ in 0..32 {
        if !matches!(hid.read(PACKET, 1), Ok(r) if !r.is_empty()) {
            break;
        }
    }
    let mut report = [0u8; PACKET];
    report[1..4].copy_from_slice(&[PAGE, command, operation]);
    report[4..4 + payload.len()].copy_from_slice(payload);
    hid.write(&report)?;
    let start = Instant::now();
    for _ in 0..32 {
        let Some(left) = TIMEOUT.checked_sub(start.elapsed()) else {
            break;
        };
        let raw = hid.read(PACKET, left.as_millis().max(1) as i32)?;
        if raw.is_empty() {
            break;
        }
        let reply = match raw.as_slice() {
            [0, rest @ ..] if rest.first() == Some(&PAGE) => rest,
            all => all,
        };
        if reply.len() < 6 || reply[0] != PAGE || reply[1] != command {
            continue;
        }
        if !reply[3..].starts_with(echo) {
            continue;
        }
        if reply[2] != RESPONSE {
            return Err(err("controller refused the command"));
        }
        let mut full = reply.to_vec();
        full.resize(PACKET - 1, 0);
        return Ok(full);
    }
    Err(err("no reply from the controller"))
}

/// Attached Gen 2 devices as (mask, LED count). Read until two reads agree.
fn topology(hid: &mut dyn Hid, outer: u8) -> Vec<(u8, u8)> {
    let mut previous = None;
    for _ in 0..4 {
        if let Ok(r) = command(hid, CMD_GEN2_TOPOLOGY, READ, &[outer], &[outer]) {
            let devices: Vec<(u8, u8)> = (0..usize::from(r[4].min(5)))
                .map(|n| (r[5 + 2 * n], r[6 + 2 * n]))
                .filter(|&(mask, leds)| mask != 0 && leds != 0)
                .collect();
            if previous.as_ref() == Some(&devices) {
                return devices;
            }
            previous = Some(devices);
        }
        sleep(Duration::from_millis(50));
    }
    previous.unwrap_or_default()
}

/// The three reports of one realtime target.
pub fn realtime_reports(outer: u8, sub: u8, colors: &[Rgb]) -> [[u8; PACKET]; 3] {
    let mut data = [0u8; MAX_LEDS * 3];
    for (slot, c) in data.as_chunks_mut::<3>().0.iter_mut().zip(colors) {
        *slot = [c.r, c.g, c.b];
    }
    let mut out = [[0u8; PACKET]; 3];
    out[0][2..6].copy_from_slice(&[CMD_REALTIME_RGB, outer, sub, MAX_LEDS as u8]);
    out[0][6..].copy_from_slice(&data[..59]);
    out[1][1..3].copy_from_slice(&[0x01, CMD_REALTIME_RGB]);
    out[1][3..].copy_from_slice(&data[59..121]);
    out[2][1..3].copy_from_slice(&[0x82, CMD_REALTIME_RGB]);
    out[2][3..62].copy_from_slice(&data[121..]);
    out
}

fn send_target(hid: &mut dyn Hid, t: Target, colors: &[Rgb]) -> Result<(), ModuleError> {
    for report in realtime_reports(t.outer, t.sub, colors) {
        hid.write(&report)?;
        sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Upstream's entry sequence: on, two black frames, on, five black frames.
fn enter_realtime(hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let all = Target {
        outer: 0xff,
        sub: 0xff,
        leds: 0,
    };
    command(hid, CMD_REALTIME_MODE, WRITE, &[1], &[1])?;
    for _ in 0..2 {
        send_target(hid, all, &[])?;
    }
    let second = Instant::now();
    command(hid, CMD_REALTIME_MODE, WRITE, &[1], &[1])?;
    for _ in 0..5 {
        send_target(hid, all, &[])?;
    }
    sleep(Duration::from_millis(104).saturating_sub(second.elapsed()));
    Ok(())
}

impl Module for Gen2 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "CoolerMasterController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        let found = entry(i);
        Identification {
            supported: found.is_some(),
            model: found.map(|d| d.1.into()),
            kind: found.map(|_| DeviceKind::LightingController),
            reason: found
                .is_none()
                .then(|| "not the lighting interface of an ARGB Gen 2 A1".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let Some((_, name, ports)) = entry(i) else {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                "unsupported device",
            ));
        };
        *self = Self::default();
        let mut zones = Vec::new();
        for port in 0..ports {
            let outer = 1 << port;
            let generation = command(hid, CMD_GENERATION, READ, &[outer], &[outer])?[4];
            match generation {
                // Gen 1: upstream shows the second layout factor, 6 to 60.
                1 => {
                    let r = command(hid, CMD_GEN1_GEOMETRY, READ, &[outer], &[outer])?;
                    let leds = usize::from(r[5]).clamp(6, MAX_LEDS);
                    zones.push(format!("Port {} (Gen1)", port + 1));
                    self.targets.push(Target {
                        outer,
                        sub: 0,
                        leds,
                    });
                }
                0 => {
                    for (mask, leds) in topology(hid, outer) {
                        zones.push(format!(
                            "Port {}, Gen2 Subport {}",
                            port + 1,
                            8 - mask.leading_zeros()
                        ));
                        self.targets.push(Target {
                            outer,
                            sub: mask,
                            leds: usize::from(leds).min(MAX_LEDS),
                        });
                    }
                }
                _ => return Err(err("unknown port generation")),
            }
        }
        if self.targets.is_empty() {
            return Err(err("no LEDs found on any port"));
        }
        let zones: Vec<Zone> = zones
            .into_iter()
            .zip(&self.targets)
            .map(|(name, t)| Zone { name, leds: t.leds })
            .collect();
        let leds = zones
            .iter()
            .enumerate()
            .flat_map(|(row, z)| {
                (0..z.leds).map(move |n| Led {
                    name: format!("{} LED {}", z.name, n + 1),
                    pos: (n as u16, row as u16),
                })
            })
            .collect();
        Ok(Capabilities {
            name: name.into(),
            kind: DeviceKind::LightingController,
            layout: LedLayout {
                width: zones.iter().map(|z| z.leds).max().unwrap_or(1) as u16,
                height: zones.len() as u16,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones,
        })
    }

    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.targets.is_empty()
            || colors.len() != self.targets.iter().map(|t| t.leds).sum::<usize>()
        {
            return Err(err("invalid frame or not initialized"));
        }
        if self.last.is_some_and(|t| t.elapsed() < PERIOD) {
            return Ok(());
        }
        if !self.realtime {
            // Set first: a half finished entry still needs the switch off.
            self.realtime = true;
            if let Err(e) = enter_realtime(hid) {
                let _ = self.shutdown(None, hid);
                return Err(e);
            }
        }
        let mut rest = colors;
        for &t in &self.targets {
            let (now, later) = rest.split_at(t.leds);
            rest = later;
            send_target(hid, t, now)?;
        }
        self.last = Some(Instant::now());
        Ok(())
    }

    /// Releases realtime mode so the controller shows its own effect again.
    fn shutdown(&mut self, _: Option<Rgb>, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        self.last = None;
        if !self.realtime {
            return Ok(());
        }
        sleep(Duration::from_millis(10));
        let mut result = command(hid, CMD_REALTIME_MODE, WRITE, &[0], &[0]);
        if result.is_err() {
            sleep(Duration::from_millis(10));
            result = command(hid, CMD_REALTIME_MODE, WRITE, &[0], &[0]);
        }
        result?;
        self.realtime = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
