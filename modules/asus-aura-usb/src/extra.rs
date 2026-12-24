// SPDX-License-Identifier: GPL-2.0-or-later
//! The smaller ASUS controllers: ROG Ally, the AIO coolers' lighting and two
//! first-generation mice. Direct colours only; none of upstream's save
//! commands is sent, and no pump or fan command exists here.
use freergb_core::Rgb;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{DeviceKind, InterfaceInfo, ModuleError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// `ROGAllyController`: two LEDs on each stick.
    Ally,
    /// `AsusAuraRyuoAIOController`, with 12 (Ryuo) or 5 (Ryujin) LEDs.
    Ryuo(u8),
    /// `AsusROGStrixLCController`.
    StrixLc,
    /// `AuraMainboardController` on the Strix LC III pump: its fixed LEDs.
    LcIii,
    /// `AsusAuraMouseGen1Controller`, Spatha.
    Spatha,
    /// `AsusAuraMouseGen1Controller`, Strix Evolve.
    Evolve,
}

/// The controller behind an interface, filtered as upstream registers it.
pub fn controller(i: &InterfaceInfo) -> Option<Extra> {
    if i.vid != 0x0b05 {
        return None;
    }
    let at = |interface: i32, page: u16| i.interface == interface && i.usage_page == page;
    let usage = |page: u16, usage: u16| i.usage_page == page && i.usage == usage;
    match i.pid {
        0x1abe | 0x1b4c if at(2, 0xff31) && i.usage == 0x76 => Some(Extra::Ally),
        0x1887 if usage(0xff72, 0xa1) => Some(Extra::Ryuo(12)),
        0x18ae if usage(0xff72, 0xa1) => Some(Extra::Ryuo(5)),
        0x879e if usage(0x00ff, 1) => Some(Extra::StrixLc),
        0x1b29 => Some(Extra::LcIii),
        0x181c | 0x1824 if at(1, 0x0008) => Some(Extra::Spatha),
        0x185b if at(1, 0x0008) => Some(Extra::Evolve),
        _ => None,
    }
}

impl Extra {
    pub fn kind(self) -> DeviceKind {
        match self {
            Self::Ally => DeviceKind::Accessory,
            Self::Ryuo(_) | Self::StrixLc | Self::LcIii => DeviceKind::LightingController,
            Self::Spatha | Self::Evolve => DeviceKind::Mouse,
        }
    }

    /// LED names, except for the LC III, which reports its own count.
    pub fn leds(self) -> Vec<String> {
        let numbered = |n: u8| (1..=n).map(|n| format!("LED {n}")).collect();
        match self {
            Self::Ally => [
                "Left Stick 1",
                "Left Stick 2",
                "Right Stick 1",
                "Right Stick 2",
            ]
            .map(String::from)
            .to_vec(),
            Self::Ryuo(n) => numbered(n),
            Self::StrixLc => numbered(4),
            Self::LcIii => Vec::new(),
            Self::Spatha => ["Side", "Scroll Wheel", "Logo"].map(String::from).to_vec(),
            Self::Evolve => vec!["Underglow".into()],
        }
    }
}

/// Selects direct mode; returns the LED count.
pub fn start(x: Extra, hid: &mut dyn Hid) -> Result<usize, ModuleError> {
    match x {
        Extra::Ally => {
            hid.send_feature(&ally(&[0x5d, 0xb9]))?;
            hid.send_feature(&ally(b"]ASUS Tech.Inc."))?;
            // `UpdateBrightness(3)`, upstream's default and maximum.
            hid.send_feature(&ally(&[0x5a, 0xba, 0xc5, 0xc4, 0x03]))?;
        }
        Extra::Ryuo(_) => {
            // `SendUpdate` with the direct mode number.
            hid.write(&report(&[0xec, 0x3b, 0x00, 0x22, 0xff]))?;
        }
        Extra::StrixLc => {
            hid.write(&report(&[0xec, 0x3b, 0x00, 0xff]))?;
        }
        Extra::LcIii => {
            hid.write(&report(&[0xec, crate::report::CONFIG_REQUEST]))?;
            let reply = hid.read(65, 100)?;
            // config table = reply[4..]; byte 0x1B is the fixed LED count.
            let count = usize::from(reply.get(31).copied().unwrap_or(0));
            if reply.get(1) != Some(&0x30) || count == 0 || count > 120 {
                return Err(crate::err("no fixed LEDs in the Aura configuration table"));
            }
            // `SendEffect(0, AURA_MODE_DIRECT)`
            hid.write(&report(&[0xec, 0x35, 0x00, 0x00, 0x00, 0xff]))?;
            return Ok(count);
        }
        // Upstream sends nothing before the Spatha's direct report.
        Extra::Spatha => {}
        Extra::Evolve => {
            // mode 1 (direct), full brightness
            evolve(0x19, 0x01, hid)?;
            evolve(0x1a, 0xff, hid)?;
        }
    }
    Ok(x.leds().len())
}

/// One frame; `colors` has the length [`start`] returned.
pub fn frame(x: Extra, colors: &[Rgb], hid: &mut dyn Hid) -> Result<(), ModuleError> {
    let bytes: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
    match x {
        Extra::Ally => {
            let mut p = ally(&[0x5a, 0xd1, 0x08, 0x0c]);
            p[4..4 + bytes.len()].copy_from_slice(&bytes);
            hid.send_feature(&p)?;
        }
        Extra::Ryuo(n) => {
            let mut p = report(&[0xec, 0x40, 0x80, 0x00, n]);
            p[5..5 + bytes.len()].copy_from_slice(&bytes);
            hid.write(&p)?;
        }
        Extra::StrixLc => {
            let mut p = report(&[0xec, 0x40, 0x00, 0xff, 4]);
            p[5..17].copy_from_slice(&bytes);
            p[17..20].copy_from_slice(&[0x77, 0x10, 0xf3]);
            hid.write(&p)?;
        }
        Extra::LcIii => {
            // `SendDirect` to the fixed LEDs' direct channel 4.
            for packet in crate::report::direct_packets(0x04, colors) {
                hid.write(&packet)?;
            }
        }
        Extra::Spatha => {
            let mut p = [0; 33];
            p[..4].copy_from_slice(&[0x10, 0x00, 0xf0, 0x00]);
            p[4..4 + bytes.len()].copy_from_slice(&bytes);
            hid.send_feature(&p)?;
        }
        Extra::Evolve => {
            for (key, &value) in [0x1c, 0x1d, 0x1e].into_iter().zip(&bytes) {
                evolve(key, value, hid)?;
            }
        }
    }
    Ok(())
}

fn report(start: &[u8]) -> [u8; 65] {
    let mut p = [0; 65];
    p[..start.len()].copy_from_slice(start);
    p
}

/// The Ally's 64-byte feature report; `]` is its report id 0x5D.
fn ally(start: &[u8]) -> [u8; 64] {
    let mut p = [0; 64];
    p[..start.len()].copy_from_slice(start);
    p
}

/// `SendUpdate`: a live setting, not the profile write (`0xDE`).
fn evolve(key: u8, value: u8, hid: &mut dyn Hid) -> Result<(), ModuleError> {
    hid.send_feature(&[0x0c, 0xc4, 0x0f, 0x00, key, value, 0, 0, 0])?;
    hid.get_feature(&[0x0c], 9)?;
    hid.delay_ms(15)
}
