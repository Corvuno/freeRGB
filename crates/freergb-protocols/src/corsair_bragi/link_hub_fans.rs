//! Fans and pumps behind an iCUE LINK hub, for display only.
//!
//! The hub gives its readings only in software mode. [`LinkHubProbe::sample`]
//! therefore opens a short software window and verifiably returns to hardware
//! mode, so the hub keeps running its own curves. No speed, no light and no
//! setting is ever sent. The switch makes the lights flicker for a moment (seen
//! by the owner on 2026-12-25), so callers should read rarely. A hub that already is in software mode belongs to
//! another program and is left alone.
//!
//! The speed at index `n` belongs to child slot `n - 1` (docs/PROTOCOLS.md).

use super::link_hub::{
    checked_sensor_values, parse_child_list, ping, ChildDevice, LinkHubProbe, ProbeError,
    EP_CHILD_DEVICES, EP_FAN_RPM, TARGET_HUB,
};
use super::packet::{Command, Mode, Property};
use freergb_device_api::HidTransport;
use std::collections::BTreeSet;

const RPM_TYPE: u16 = 0x25;
/// Faster than any fan or pump; such a value is a reading error.
const MAX_RPM: u16 = 10_000;

/// One reading of the hub.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HubSample {
    /// `None` if the list could not be read.
    pub children: Option<Vec<ChildDevice>>,
    pub rpm: Vec<Option<u16>>,
}

#[derive(Debug, thiserror::Error)]
pub enum SampleError {
    /// Another program has the hub in software mode.
    #[error("the hub is controlled by another program")]
    InUse,
    /// The hub did not confirm hardware mode. The caller has to go on trying
    /// ([`LinkHubProbe::end_window`]), as the fans may not follow the
    /// temperature until then.
    #[error("the hub did not return to hardware mode")]
    NotRestored,
    #[error(transparent)]
    Probe(#[from] ProbeError),
}

impl<T: HidTransport> LinkHubProbe<T> {
    /// Reads the connected devices and their speeds.
    pub fn sample(&mut self) -> Result<HubSample, SampleError> {
        self.ok(ping(TARGET_HUB), Command::Ping)?;
        if self.property(Property::Mode)? != Mode::Hardware as u32 {
            return Err(SampleError::InUse);
        }
        // Even a switch without an answer may have worked.
        let read = self.set_mode(Mode::Software).and_then(|()| {
            let children = self
                .read_endpoint(EP_CHILD_DEVICES)
                .ok()
                .and_then(|data| parse_child_list(&data).ok());
            let rpm = self.read_endpoint(EP_FAN_RPM)?;
            Ok((children, rpm))
        });
        if !self.end_window() {
            return Err(SampleError::NotRestored);
        }
        let (children, rpm) = read?;
        let rpm = checked_sensor_values(&rpm, RPM_TYPE).map_err(ProbeError::Refused)?;
        Ok(HubSample {
            children,
            rpm: rpm
                .into_iter()
                .map(|value| value.filter(|rpm| *rpm <= MAX_RPM))
                .collect(),
        })
    }

    /// Gives the hub back to its own control. True once it has confirmed that.
    pub fn end_window(&mut self) -> bool {
        (0..3).any(|_| {
            self.set_mode(Mode::Hardware).is_ok()
                && self.property(Property::Mode).ok() == Some(Mode::Hardware as u32)
        })
    }

    /// Whether the hub waits for a program instead of running by itself.
    pub fn in_software_mode(&mut self) -> Result<bool, ProbeError> {
        self.ok(ping(TARGET_HUB), Command::Ping)?;
        Ok(self.property(Property::Mode)? != Mode::Hardware as u32)
    }
}

/// A fan or pump the user can recognise.
#[derive(Debug, Clone, PartialEq)]
pub struct HubFan {
    /// Stays the same when devices are plugged in another order, as far as the
    /// hub reports a serial number for this one.
    pub key: String,
    pub name: String,
    pub slot: usize,
    pub rpm: Option<u16>,
}

/// Short product name. Facts from the device table of OpenLinkHub, see
/// docs/PROTOCOLS.md; only 1, 2, 15, 17 and 27 were seen on a real hub.
fn product(child: Option<&ChildDevice>) -> &'static str {
    let Some(child) = child else {
        return "LINK device";
    };
    match child.device_type {
        1 => "QX fan",
        2 => "LX fan",
        3 | 4 => "RX MAX fan",
        15 | 19 => "RX fan",
        7 | 17 => "AIO pump",
        12 => "XD5 pump",
        25 => "XD6 pump",
        10 => "XG3 graphics card fan",
        11 => "Power supply fan",
        16 => "VRM fan",
        27 => "Commander Duo fan",
        _ => "LINK device",
    }
}

/// FNV-1a: names a device without giving away its serial number.
pub fn short_id(serial: &str) -> String {
    let hash = serial
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// The fans in the order of the chain. `slots` are the slots that have ever
/// reported a speed: a single failed reading must not hide a fan.
pub fn fans(sample: &HubSample, children: &[ChildDevice], slots: &BTreeSet<usize>) -> Vec<HubFan> {
    let at = |slot: usize| children.iter().find(|child| child.slot == slot);
    let numbered = |slot: usize| {
        let name = product(at(slot));
        let same: Vec<usize> = slots
            .iter()
            .copied()
            .filter(|other| product(at(*other)) == name)
            .collect();
        match same.iter().position(|other| *other == slot) {
            Some(i) if same.len() > 1 => format!("{name} {}", i + 1),
            _ => name.to_owned(),
        }
    };
    slots
        .iter()
        .map(|&slot| {
            let unique = at(slot).filter(|child| {
                !child.id.trim().is_empty()
                    && children.iter().filter(|other| other.id == child.id).count() == 1
            });
            HubFan {
                key: unique.map_or_else(|| format!("slot{slot}"), |child| short_id(&child.id)),
                name: numbered(slot),
                slot,
                rpm: sample.rpm.get(slot + 1).copied().flatten(),
            }
        })
        .collect()
}

/// Slots with a speed in this sample.
pub fn reporting(sample: &HubSample) -> impl Iterator<Item = usize> + '_ {
    // Index 0 is the hub itself.
    (1..sample.rpm.len())
        .filter(|index| sample.rpm[*index].is_some())
        .map(|index| index - 1)
}
