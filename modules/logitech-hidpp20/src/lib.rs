// SPDX-License-Identifier: GPL-2.0-or-later
//! Logitech G502 X PLUS: direct colours for its eight LEDs, over the Lightspeed
//! receiver or the cable.
//!
//! Port of the G502 X path of OpenRGB's `LogitechHIDPP20Controller`. The mouse
//! sleeps and reconnects on its own, so a mouse that stops answering is not an
//! error: colours are kept and lighting is taken over again when it returns.
pub mod link;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use link::{Answer, Events, Link, Patience, CHECK, FRAME, PROBE, SETUP, WIRED_INDEX};

pub const MODULE_ID: &str = "logitech-hidpp20";
const TICK_MS: u64 = 1000;
/// Rounds over the receiver's slots, so moving the mouse during setup is enough.
const SEARCH_ROUNDS: usize = 4;
const RECEIVER_SLOTS: std::ops::RangeInclusive<u8> = 1..=6;

const ROOT: u8 = 0;
const FEATURE_NAME: u16 = 0x0005;
const FEATURE_WIRELESS_STATUS: u16 = 0x1D4B;
const FEATURE_RGB_EFFECTS: u16 = 0x8071;
const FEATURE_PROFILES: u16 = 0x8100;
const FEATURE_PER_LED: u16 = 0x8081;

/// Marks a lighting effect as set. Without it the G502 X PLUS acknowledges the
/// command and changes nothing (seen on hardware by OpenRGB and OpenGHub), so
/// another program's effect stays on top of our colours. The mouse may store such
/// an effect, as it does when G HUB sends the same two at every start. They are
/// therefore spaced out: after 1 s, 2 s, 4 s and so on, at most this many seconds.
const APPLY: u8 = 1;
const MAX_PREPARE_PAUSE: u32 = 32;
/// Seconds without preparation after which the pauses start short again.
const CALM: u32 = 60;
/// Lighting control: software (3) with the effect engine suspended (bit 0), and
/// the flags of a mouse in use. Read with `GetSWControl`, as Solaar does.
const SOFTWARE_MODE: u8 = 3;
const EFFECTS_HELD: u8 = 1;
const IN_USE: u8 = 5;

/// `g502x_led_names` and `g502x_map`: LED name and place on a 7 x 3 grid.
const LEDS: [(&str, u16, u16); 8] = [
    ("LED A", 6, 2),
    ("LED B", 6, 0),
    ("LED C", 0, 0),
    ("LED D", 1, 1),
    ("LED E", 5, 1),
    ("LED F", 4, 1),
    ("LED G", 3, 1),
    ("LED H", 2, 1),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Power {
    Active,
    /// The mouse reported inactivity; it goes dark after this many ticks.
    Idle(u64),
    Sleeping,
}

struct Mouse {
    link: Link,
    zones: Vec<u8>,
    effects: u8,
    card: Option<[u8; 2]>,
    sleep_ticks: Option<u64>,
    /// We hold the lighting; false before the first frame and after a lost link.
    claimed: bool,
    /// Another program also sets this mouse's lighting.
    shared: bool,
    /// It took the lighting; our colours may be written but not visible.
    taken: bool,
    /// Seconds until the lighting may be prepared again, the length of the last
    /// such pause, and the seconds since then.
    prepare_in: u32,
    prepare_pause: u32,
    calm: u32,
    /// The mouse reports who holds its lighting in the form we expect.
    readable: bool,
    power: Power,
    wanted: Option<Vec<Rgb>>,
    sent: Option<Vec<Rgb>>,
    /// Accepted by the mouse, but it was too busy to show them yet.
    staged: Option<Vec<Rgb>>,
}

#[derive(Default)]
pub struct LogitechHidpp20 {
    mouse: Option<Mouse>,
}

fn fail(code: ErrorCode, message: impl Into<String>) -> ModuleError {
    ModuleError::new(code, message)
}

/// `Root.GetFeature`: index of a feature, `Some(0)` when absent, `None` if silent.
fn feature(
    link: &mut Link,
    h: &mut dyn Hid,
    page: u16,
    patience: Patience,
) -> Result<Option<u8>, ModuleError> {
    Ok(
        match link.request(h, ROOT, 0x00, &page.to_be_bytes(), patience)? {
            Answer::Data(d) => Some(d[0]),
            Answer::Refused(_) => Some(0),
            Answer::Silent => None,
        },
    )
}

fn device_name(link: &mut Link, h: &mut dyn Hid) -> Result<Option<String>, ModuleError> {
    let index = match feature(link, h, FEATURE_NAME, PROBE)? {
        Some(index) if index != 0 => index,
        _ => return Ok(None),
    };
    let Some(count) = link.request(h, index, 0x00, &[], SETUP)?.data() else {
        return Ok(None);
    };
    let length = usize::from(count[0]);
    if !(1..=64).contains(&length) {
        return Ok(None);
    }
    let mut name = Vec::new();
    while name.len() < length {
        let request = [name.len() as u8];
        let Some(part) = link.request(h, index, 0x10, &request, SETUP)?.data() else {
            return Ok(None);
        };
        name.extend_from_slice(&part[..(length - name.len()).min(16)]);
    }
    let name = String::from_utf8_lossy(&name);
    Ok(Some(name.trim_end_matches('\0').trim().to_owned()))
}

/// The G502 X (without PLUS) shares the receiver but has no lighting; it is told
/// apart by the missing per-LED feature.
fn is_g502x(name: &str) -> bool {
    name.to_ascii_uppercase().contains("G502 X")
}

fn find(h: &mut dyn Hid, detector: &table::Detector) -> Result<(Link, String), ModuleError> {
    let candidates: Vec<u8> = if detector.receiver {
        RECEIVER_SLOTS.collect()
    } else {
        vec![WIRED_INDEX]
    };
    let mut other = None;
    for _ in 0..SEARCH_ROUNDS {
        for &index in &candidates {
            let mut link = Link {
                index,
                ..Default::default()
            };
            match device_name(&mut link, h)? {
                Some(name) if is_g502x(&name) => return Ok((link, name)),
                Some(name) => other = Some(name),
                None => {}
            }
        }
    }
    Err(match other {
        Some(name) => fail(
            ErrorCode::Unsupported,
            format!("this receiver answers for \"{name}\", not for a G502 X PLUS"),
        ),
        None => fail(
            ErrorCode::Timeout,
            "the mouse does not answer; switch it on and move it, then retry",
        ),
    })
}

impl Mouse {
    /// Read-only: collects feature indices, LED numbers and firmware timers.
    fn discover(mut link: Link, h: &mut dyn Hid) -> Result<Self, ModuleError> {
        let silent = || {
            fail(
                ErrorCode::Timeout,
                "the mouse stopped answering during setup",
            )
        };
        let mut index = |h: &mut dyn Hid, page| -> Result<u8, ModuleError> {
            feature(&mut link, h, page, SETUP)?.ok_or_else(silent)
        };
        let rgb = index(h, FEATURE_RGB_EFFECTS)?;
        let per_led = index(h, FEATURE_PER_LED)?;
        if rgb == 0 || per_led == 0 {
            return Err(fail(
                ErrorCode::Unsupported,
                "this mouse has no controllable lighting (G502 X without PLUS?)",
            ));
        }
        let wireless_status = index(h, FEATURE_WIRELESS_STATUS)?;
        // Never written to; only shows when another program switches profiles.
        let profiles = index(h, FEATURE_PROFILES)?;
        link.rgb = rgb;
        link.per_led = per_led;
        link.wireless_status = wireless_status;
        link.profiles = profiles;

        // Bitmap of LED numbers; the G502 X has all of them on page 0.
        let bitmap = link
            .request(h, per_led, 0x00, &[0, 0, 0], SETUP)?
            .data()
            .ok_or_else(silent)?;
        let zones: Vec<u8> = (1..112u8)
            .filter(|n| bitmap[2 + usize::from(n / 8)] & (1 << (n % 8)) != 0)
            .take(LEDS.len())
            .collect();
        if zones.len() != LEDS.len() {
            return Err(fail(
                ErrorCode::Unsupported,
                format!(
                    "expected {} LEDs, the mouse reports {}",
                    LEDS.len(),
                    zones.len()
                ),
            ));
        }
        let effects = link
            .request(h, rgb, 0x00, &[0, 0xFF], SETUP)?
            .data()
            .ok_or_else(silent)?[4];
        // Template bytes that the vendor software reads here and echoes later.
        let card = link
            .request(h, rgb, 0x00, &[0xFF, 0x00, 0x01, 0x00, 0x01], SETUP)?
            .data()
            .map(|d| [d[10], d[11]]);
        // While software holds the lighting the mouse no longer goes dark by
        // itself. Its own timers tell how long after "idle" that would be.
        let sleep_ticks = link
            .request(h, rgb, 0x70, &[0], SETUP)?
            .data()
            .and_then(|d| {
                let idle = u64::from(u16::from_be_bytes([d[3], d[4]]));
                let sleep = u64::from(u16::from_be_bytes([d[5], d[6]]));
                (sleep > 0).then(|| (sleep.saturating_sub(idle) * 1000 / TICK_MS).max(1))
            });
        Ok(Self {
            link,
            zones,
            effects,
            card,
            sleep_ticks,
            claimed: false,
            shared: false,
            taken: false,
            prepare_in: 0,
            prepare_pause: 0,
            calm: 0,
            readable: false,
            power: Power::Active,
            wanted: None,
            sent: None,
            staged: None,
        })
    }

    fn rgb(
        &mut self,
        h: &mut dyn Hid,
        function: u8,
        data: &[u8],
        patience: Patience,
    ) -> Result<bool, ModuleError> {
        let feature = self.link.rgb;
        let answer = self.link.request(h, feature, function, data, patience)?;
        Ok(matches!(answer, Answer::Data(_)))
    }

    /// `SetSWControl`: flags 6 while taking over, 5 in use, 3 idle, mode 0 releases.
    fn software_control(
        &mut self,
        h: &mut dyn Hid,
        mode: u8,
        flags: u8,
    ) -> Result<bool, ModuleError> {
        self.rgb(h, 0x50, &[1, mode, flags], FRAME)
    }

    /// `ClaimSWControlIfNeeded` followed by `DoObservedPerKeyPrep`, with one
    /// difference. The switch between onboard profile and host mode is left as it
    /// is, because it also decides who controls DPI and buttons.
    fn claim(&mut self, h: &mut dyn Hid) -> Result<bool, ModuleError> {
        (self.sent, self.staged) = (None, None);
        if !(self.software_control(h, 3, 6)? && self.rgb(h, 0x80, &[1, 1], FRAME)?) {
            return Ok(false);
        }
        if let Some([a, b]) = self.card {
            let first = [0xFF, 2, 0, 0, 0, 0, 0, 0, a, b, 0, 0, APPLY];
            if !(self.rgb(h, 0x10, &first, FRAME)? && self.show_leds(h)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `GetSWControl`: mode and flags, `None` when silent.
    fn control(&mut self, h: &mut dyn Hid) -> Result<Option<[u8; 2]>, ModuleError> {
        let feature = self.link.rgb;
        Ok(
            match self.link.request(h, feature, 0x50, &[0, 0, 0], CHECK)? {
                Answer::Data(d) => Some([d[1], d[2]]),
                Answer::Refused(_) => Some([0, 0]),
                Answer::Silent => None,
            },
        )
    }

    /// Notices lighting that was lost without an event: another program took or
    /// released it, or the mouse slept and restarted. Clears `claimed` then.
    fn check(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.claimed {
            return Ok(());
        }
        let Some([mode, flags]) = self.control(h)? else {
            self.claimed = false;
            self.power = Power::Active;
            return Ok(());
        };
        if !self.readable {
            return Ok(());
        }
        if mode != SOFTWARE_MODE || flags & EFFECTS_HELD == 0 {
            self.claimed = false;
            self.power = Power::Active;
        } else if self.power != Power::Active && flags == IN_USE {
            // Another program saw the mouse wake up before we did.
            self.power = Power::Active;
            self.sent = None;
            self.claimed = self.rgb(h, 0x80, &[1, 1], FRAME)?;
        }
        Ok(())
    }

    fn prepared(&mut self) {
        self.prepare_pause = (self.prepare_pause * 2).clamp(1, MAX_PREPARE_PAUSE);
        self.prepare_in = self.prepare_pause;
        self.calm = 0;
    }

    fn second_passed(&mut self) {
        self.prepare_in = self.prepare_in.saturating_sub(1);
        self.calm = self.calm.saturating_add(1);
        if self.calm > CALM {
            self.prepare_pause = 0;
        }
    }

    /// Ends the running effect, so that the colours of single LEDs show.
    fn show_leds(&mut self, h: &mut dyn Hid) -> Result<bool, ModuleError> {
        let effect = [0xFF, self.effects, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, APPLY];
        self.rgb(h, 0x10, &effect, FRAME)
    }

    /// Shows the staged colours. False when the mouse is silent. A busy mouse
    /// keeps them for the next frame: sending them again would keep it busy.
    fn commit(&mut self, h: &mut dyn Hid) -> Result<bool, ModuleError> {
        let feature = self.link.per_led;
        match self.link.request(h, feature, 0x70, &[0; 16], FRAME)? {
            Answer::Data(_) => self.sent = self.staged.take(),
            Answer::Refused(_) => {}
            Answer::Silent => return Ok(false),
        }
        Ok(true)
    }

    /// Writes changed LEDs and latches them. False when the mouse is silent. A
    /// refused frame is not: the next one then repeats all colours.
    fn write_colors(&mut self, h: &mut dyn Hid, colors: &[Rgb]) -> Result<bool, ModuleError> {
        if self.staged.is_some() {
            let answered = self.commit(h)?;
            if !answered || self.staged.is_some() {
                return Ok(answered);
            }
        }
        let sent = self.sent.take();
        let changed: Vec<u8> = (0..colors.len())
            .filter(|&n| sent.as_ref().is_none_or(|s| s[n] != colors[n]))
            .flat_map(|n| [self.zones[n], colors[n].r, colors[n].g, colors[n].b])
            .collect();
        if changed.is_empty() {
            self.sent = sent;
            return Ok(true);
        }
        for four in changed.chunks(16) {
            let feature = self.link.per_led;
            match self.link.request(h, feature, 0x10, four, FRAME)? {
                Answer::Data(_) => {}
                Answer::Refused(_) => return Ok(true),
                Answer::Silent => return Ok(false),
            }
        }
        self.staged = Some(colors.to_vec());
        self.commit(h)
    }

    fn paint(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(colors) = self.wanted.clone() else {
            return Ok(());
        };
        if self.power == Power::Sleeping {
            return Ok(());
        }
        if self.claimed && self.taken && self.prepare_in == 0 {
            self.taken = false;
            (self.sent, self.staged) = (None, None);
            self.check(h)?;
            if self.claimed {
                self.prepared();
                self.show_leds(h)?;
            }
        }
        if self.claimed {
            self.claimed = self.write_colors(h, &colors)?;
            return Ok(());
        }
        if self.prepare_in > 0 {
            return Ok(());
        }
        self.prepared();
        self.claimed = self.claim(h)?
            && self.write_colors(h, &colors)?
            && self.software_control(h, SOFTWARE_MODE, IN_USE)?;
        if self.claimed {
            self.power = Power::Active;
            self.taken = false;
            self.readable = self
                .control(h)?
                .is_some_and(|[mode, flags]| mode == SOFTWARE_MODE && flags & EFFECTS_HELD != 0);
        }
        Ok(())
    }

    fn handle_events(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.link.drain(h)?;
        let events = std::mem::take(&mut self.link.events);
        self.react(h, events)
    }

    fn react(&mut self, h: &mut dyn Hid, events: Events) -> Result<(), ModuleError> {
        if events.reconnected {
            self.claimed = false;
            self.power = Power::Active;
            return Ok(());
        }
        if events.overpainted {
            // Answer with our colours, not with a new take-over: that would make
            // the other program take over again in turn.
            self.shared = true;
            (self.sent, self.staged) = (None, None);
        }
        self.shared |= events.taken;
        self.taken |= events.taken;
        match events.activity {
            Some(false) if self.claimed && self.power == Power::Active => {
                if let Some(ticks) = self.sleep_ticks {
                    self.software_control(h, 3, 3)?;
                    self.power = Power::Idle(ticks);
                }
            }
            Some(true) if self.power != Power::Active => {
                let was_dark = self.power == Power::Sleeping;
                self.power = Power::Active;
                self.sent = None;
                let awake = (!was_dark || self.rgb(h, 0x80, &[1, 1], FRAME)?)
                    && self.software_control(h, SOFTWARE_MODE, IN_USE)?;
                self.claimed &= awake;
            }
            _ => {}
        }
        Ok(())
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.second_passed();
        self.handle_events(h)?;
        match self.power {
            Power::Idle(0) => {
                self.power = Power::Sleeping;
                if !self.rgb(h, 0x80, &[1, 3, 0], FRAME)? {
                    self.claimed = false;
                    self.power = Power::Active;
                }
            }
            Power::Idle(n) => self.power = Power::Idle(n - 1),
            Power::Active | Power::Sleeping => {}
        }
        let held = self.claimed;
        self.check(h)?;
        if held && !self.claimed {
            // Taken back at once when another program let go; a mouse that is
            // silent is asked again at the next tick.
            return self.regain(h);
        }
        if self.claimed {
            if self.shared && self.power == Power::Active {
                // Also covers changes of the other program that we did not see.
                self.sent = None;
                self.paint(h)?;
            }
            return Ok(());
        }
        self.regain(h)
    }

    /// Asleep or out of range: one question, and only an answer gets a repaint.
    fn regain(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        match feature(&mut self.link, h, FEATURE_RGB_EFFECTS, PROBE)? {
            Some(_) => self.paint(h),
            None => Ok(()),
        }
    }
}

impl Module for LogitechHidpp20 {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "LogitechHIDPP20Controller".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn tick_interval_ms(&self) -> Option<u64> {
        Some(TICK_MS)
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        self.mouse = None;
        let detector = table::device(i)
            .ok_or_else(|| fail(ErrorCode::Unsupported, "unsupported Logitech interface"))?;
        let (link, name) = find(h, detector)?;
        self.mouse = Some(Mouse::discover(link, h)?);
        Ok(Capabilities {
            name: format!("Logitech {name}"),
            kind: DeviceKind::Mouse,
            layout: LedLayout {
                width: 7,
                height: 3,
                leds: LEDS
                    .iter()
                    .map(|&(name, x, y)| Led {
                        name: name.into(),
                        pos: (x, y),
                    })
                    .collect(),
            },
            firmware: None,
            restore: Restore::Firmware,
            zones: vec![Zone {
                name: "Mouse LEDs".into(),
                leds: LEDS.len(),
            }],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(mouse) = self.mouse.as_mut().filter(|_| colors.len() == LEDS.len()) else {
            return Err(fail(ErrorCode::Protocol, "invalid G502 X PLUS frame"));
        };
        let first = mouse.wanted.is_none();
        mouse.wanted = Some(colors.to_vec());
        mouse.handle_events(h)?;
        // After a lost link the tick decides when the mouse is back, so a mouse
        // that is switched off does not cost every frame a timeout.
        if mouse.claimed || first {
            mouse.paint(h)?;
        }
        Ok(())
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        match self.mouse.as_mut() {
            Some(mouse) if mouse.wanted.is_some() => mouse.tick(h),
            _ => Ok(()),
        }
    }

    /// Hands the lighting back to the mouse.
    fn shutdown(&mut self, _: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if let Some(mut mouse) = self.mouse.take().filter(|m| m.wanted.is_some()) {
            mouse.software_control(h, 0, 0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
