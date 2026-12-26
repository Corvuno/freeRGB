// SPDX-License-Identifier: GPL-2.0-or-later
//! Dell G Series laptop lighting, ported from OpenRGB `AlienwareController`
//! at bbc77470a7cba56af60989e54ba910d5ac66a3ac. Static colour only, through the
//! animation slot upstream documents as not saved.

use std::collections::VecDeque;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MAX_DELAY_MS, MODULE_API,
};

pub const MODULE_ID: &str = "alienware-g-series";
pub const VID: u16 = 0x187C;
pub const PIDS: [u16; 2] = [0x0550, 0x0551];
/// Report id 0 and 33 bytes.
pub const REPORT_LEN: usize = 34;
const NAME: &str = "Dell G Series LED Controller";

const CMD_REPORT: u8 = 0x20;
const CMD_USER_ANIM: u8 = 0x21;
const CMD_SELECT_ZONES: u8 = 0x23;
const CMD_ADD_ACTION: u8 = 0x24;
const CMD_DIM: u8 = 0x26;
const ANIM_NEW: u8 = 0x01;
/// Finish and play. `0x02`, finish and save, is never sent.
const ANIM_FINISH_PLAY: u8 = 0x03;

/// Upstream pauses after each report, and longer after finishing an animation.
const PAUSE_MS: u64 = 60;
const FINISH_PAUSE_MS: u64 = 1000;
/// Sleeping per call, so that a call stays within the host's two seconds.
const BUDGET_MS: u64 = 1200;
/// Most zones accepted from the configuration report.
const MAX_ZONES: usize = 32;

/// Zone count quirks and hardware zone ids by platform id.
fn zone_count(platform: u16, reported: u8) -> usize {
    match platform {
        0x0A01 => 16,
        0x0C01 | 0x0E03 | 0x0E07 | 0x0E0A => 4,
        _ => usize::from(reported),
    }
}

fn zone_id(platform: u16, index: u8) -> u8 {
    match platform {
        0x0E07 | 0x0E0A => 0x10 + index,
        _ => index,
    }
}

fn zone_name(platform: u16, index: usize) -> String {
    match (platform, index) {
        (0x0C01 | 0x0E03 | 0x0E07 | 0x0E0A, 0..=3) => {
            ["Left", "Middle", "Right", "Numpad"][index].into()
        }
        (0x0A01, 0..=3) => ["Left", "Center Left", "Center Right", "Right"][index].into(),
        (0x0A01, 4..=15) => format!("Light Bar {}", index - 3),
        _ => format!("Zone {}", index + 1),
    }
}

fn report(body: &[u8]) -> [u8; REPORT_LEN] {
    let mut p = [0; REPORT_LEN];
    p[1] = 0x03;
    p[2..2 + body.len()].copy_from_slice(body);
    p
}

pub fn animation_report(subcommand: u8) -> [u8; REPORT_LEN] {
    // Slot 0xFFFF, duration 0.
    report(&[CMD_USER_ANIM, 0, subcommand, 0xFF, 0xFF, 0, 0])
}

pub fn select_report(zone: u8) -> [u8; REPORT_LEN] {
    report(&[CMD_SELECT_ZONES, 1, 0, 1, zone])
}

/// Static colour action: mode 0, 2000 ms, tempo 0x00FA.
pub fn color_report(c: Rgb) -> [u8; REPORT_LEN] {
    report(&[CMD_ADD_ACTION, 0, 0x07, 0xD0, 0x00, 0xFA, c.r, c.g, c.b])
}

/// Dim 0 percent for all zones.
pub fn dim_report(ids: &[u8]) -> Vec<[u8; REPORT_LEN]> {
    ids.chunks(25)
        .map(|chunk| {
            let mut p = report(&[CMD_DIM, 0, 0, chunk.len() as u8]);
            p[6..6 + chunk.len()].copy_from_slice(chunk);
            p
        })
        .collect()
}

pub fn device_list() -> serde_json::Value {
    PIDS.iter()
        .map(|pid| serde_json::json!({"name":NAME,"vid":VID,"pid":pid,"kind":"laptop","interface":null,"usage_page":null}))
        .collect()
}

fn refuse(message: &str) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, message)
}

fn pause(hid: &mut dyn Hid, mut ms: u64) -> Result<(), ModuleError> {
    while ms > 0 {
        let step = ms.min(MAX_DELAY_MS);
        match hid.delay_ms(step) {
            Err(e) if e.code == ErrorCode::Unsupported => return Ok(()),
            other => other?,
        }
        ms -= step;
    }
    Ok(())
}

/// Sends a report, pauses and returns the controller's answer.
fn exchange(
    hid: &mut dyn Hid,
    request: &[u8; REPORT_LEN],
    wait: u64,
) -> Result<Vec<u8>, ModuleError> {
    hid.send_feature(request)?;
    pause(hid, wait)?;
    let answer = hid.get_feature(&[0x00], REPORT_LEN)?;
    if answer.len() < 8 {
        return Err(refuse("short answer from the lighting controller"));
    }
    Ok(answer)
}

#[derive(Debug, Clone, Copy)]
enum Step {
    New,
    Select(u8),
    Color(Rgb),
    Play,
}

impl Step {
    fn wait(self) -> u64 {
        match self {
            Step::Play => FINISH_PAUSE_MS,
            _ => PAUSE_MS,
        }
    }

    fn run(self, hid: &mut dyn Hid) -> Result<(), ModuleError> {
        let request = match self {
            Step::New => animation_report(ANIM_NEW),
            Step::Select(zone) => select_report(zone),
            Step::Color(c) => color_report(c),
            Step::Play => animation_report(ANIM_FINISH_PLAY),
        };
        let answer = exchange(hid, &request, self.wait())?;
        // Upstream's checks: a zero byte 1 means the controller has crashed.
        let ok = match self {
            Step::New => answer[1] != 0,
            Step::Play => answer[1] != 0 && answer[5] == 0,
            _ => answer[1] == 0x03 && answer[..] != request[..],
        };
        if ok {
            Ok(())
        } else {
            Err(refuse("the lighting controller rejected a command"))
        }
    }
}

#[derive(Default)]
pub struct Device {
    /// Hardware zone ids; empty until initialised.
    zones: Vec<u8>,
    queue: VecDeque<Step>,
    /// Colours of the animation that is queued or playing.
    target: Option<Vec<Rgb>>,
}

impl Module for Device {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "AlienwareController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        // Upstream registers no interface or usage filter.
        let supported = i.vid == VID && PIDS.contains(&i.pid);
        Identification {
            supported,
            model: supported.then(|| NAME.into()),
            kind: supported.then_some(DeviceKind::Laptop),
            reason: (!supported).then(|| "not a Dell G Series lighting controller".into()),
        }
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        hid: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = self.identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_default(),
            ));
        }
        *self = Self::default();
        let config = exchange(hid, &report(&[CMD_REPORT, 0x02]), PAUSE_MS)?;
        if config[1] != 0x03 {
            return Err(refuse("no configuration from the lighting controller"));
        }
        let platform = u16::from_be_bytes([config[4], config[5]]);
        let count = zone_count(platform, config[6]);
        if count == 0 || count > MAX_ZONES {
            return Err(refuse("implausible zone count"));
        }
        let firmware = exchange(hid, &report(&[CMD_REPORT, 0x00]), PAUSE_MS)?;
        let ids: Vec<u8> = (0..count as u8).map(|n| zone_id(platform, n)).collect();
        for request in dim_report(&ids) {
            exchange(hid, &request, PAUSE_MS)?;
        }
        self.zones = ids;
        let names: Vec<String> = (0..count).map(|n| zone_name(platform, n)).collect();
        Ok(Capabilities {
            name: NAME.into(),
            kind: DeviceKind::Laptop,
            layout: LedLayout {
                width: count as u16,
                height: 1,
                leds: names
                    .iter()
                    .enumerate()
                    .map(|(n, name)| Led {
                        name: name.clone(),
                        pos: (n as u16, 0),
                    })
                    .collect(),
            },
            firmware: Some(format!("{}.{}.{}", firmware[4], firmware[5], firmware[6])),
            restore: Restore::LastFrame,
            zones: names
                .into_iter()
                .map(|name| Zone { name, leds: 1 })
                .collect(),
        })
    }

    /// An animation takes longer than one call may, so it is queued and sent
    /// over several frames. New colours are taken once it is playing.
    fn frame(&mut self, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.zones.is_empty() || colors.len() != self.zones.len() {
            return Err(refuse("invalid Dell G Series frame"));
        }
        if self.queue.is_empty() {
            if self.target.as_deref() == Some(colors) {
                return Ok(());
            }
            self.queue.push_back(Step::New);
            for (&zone, &color) in self.zones.iter().zip(colors) {
                self.queue.push_back(Step::Select(zone));
                self.queue.push_back(Step::Color(color));
            }
            self.queue.push_back(Step::Play);
            self.target = Some(colors.to_vec());
        }
        let mut slept = 0;
        while let Some(&step) = self.queue.front() {
            if slept + step.wait() > BUDGET_MS {
                break;
            }
            if let Err(e) = step.run(hid) {
                self.queue.clear();
                self.target = None;
                return Err(e);
            }
            slept += step.wait();
            self.queue.pop_front();
        }
        Ok(())
    }

    fn shutdown(&mut self, _: Option<Rgb>, _: &mut dyn Hid) -> Result<(), ModuleError> {
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
