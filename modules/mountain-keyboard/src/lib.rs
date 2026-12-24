// SPDX-License-Identifier: GPL-2.0-or-later
//! Mountain Everest keyboard: direct colours for keys, numpad and edge lights.
//!
//! The first frame goes out as OpenRGB's "Custom" mode does (start, colours,
//! finish), later ones as its "Direct" mode: only the packets that changed.
//! Those follow each other faster than upstream's 5 ms, because ten of them had
//! to fit in one frame; see [`FAST_DELAY_MS`].
//! Every second the module asks which lighting the keyboard shows. A keyboard
//! takes packets even when it no longer shows them, so without that question a
//! frozen one looks healthy. A fault makes the service connect it anew.
//! Nothing is saved to the keyboard. The display dial's colour is part of the
//! saved configuration upstream, so it is not driven here.
pub mod devices_table;
pub mod layout_table;
pub mod report;
pub mod table;

use freergb_core::{Led, LedLayout, Rgb};
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{
    Capabilities, DeviceKind, ErrorCode, Identification, InterfaceInfo, ModuleError, ModuleInfo,
    Restore, Zone, MODULE_API,
};
use std::time::{Duration, Instant};

pub const MODULE_ID: &str = "mountain-keyboard";
const PACKET_DELAY_MS: u64 = 5;
const COMMAND_DELAY_MS: u64 = 10;
/// Pause between the packets of a running effect. Not from upstream: a write
/// already waits until the keyboard has taken the packet. If one fails, the
/// module returns to upstream's pace; colours that come to rest are sent again
/// at that pace, so a packet the keyboard dropped does not stay visible.
const FAST_DELAY_MS: u64 = 1;
/// Colour packets without any answer after which a keyboard that answered them
/// before counts as frozen: about a second of a running effect.
const LOST_LIMIT: u32 = 300;
/// Answered frames before the keyboard is held to it. An answer to another
/// packet looks the same, so one is not enough.
const ANSWERS_KNOWN: u32 = 10;
const TICK_MS: u64 = 1000;
/// Longest wait for the answer to the state question.
const STATE_MS: i32 = 100;
/// State questions in a row that may fail before the keyboard counts as frozen.
const STATE_LIMIT: u32 = 3;
/// Ticks after which all colours are sent anew, for a freeze that neither the
/// state nor the answers show.
const REFRESH_TICKS: u32 = 300;
/// Pause before starting over after a failed packet.
const RECOVERY_DELAY_MS: u64 = 100;
/// Equal frames after which colours count as resting.
const RESTING_FRAMES: u32 = 15;

type Buffers = ([u8; report::KEY_BYTES], [u8; report::EDGE_BYTES]);

#[derive(Default)]
pub struct MountainKeyboard {
    active: bool,
    /// Colours the keyboard has accepted; `None` until the first frame.
    sent: Option<Buffers>,
    /// The keyboard failed at the fast pace.
    slow: bool,
    /// Packets went out at the fast pace since the last complete slow frame.
    unproven: bool,
    resting: u32,
    /// Frames that the keyboard has answered.
    answers: u32,
    /// Colour packets sent since its last answer to one.
    unanswered: u32,
    /// The keyboard reported our lighting mode once, so its state can be trusted.
    state_known: bool,
    /// State questions in a row without the right answer.
    wrong: u32,
    ticks: u32,
}

fn frozen(message: String) -> ModuleError {
    ModuleError::new(ErrorCode::Timeout, message)
}

/// Waits for the report that starts with `head`. Key presses and answers to
/// other programs arrive here too.
fn answer(h: &mut dyn Hid, head: [u8; 2], wait_ms: i32) -> Result<Option<Vec<u8>>, ModuleError> {
    let end = Instant::now() + Duration::from_millis(wait_ms as u64);
    for _ in 0..32 {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        let r = h.read(64, left)?;
        if r.is_empty() {
            break;
        }
        if r.starts_with(&head) {
            return Ok(Some(r));
        }
    }
    Ok(None)
}

/// Reads what has arrived; true when an answer to a colour packet was among it.
fn drain(h: &mut dyn Hid) -> Result<bool, ModuleError> {
    let mut answered = false;
    for _ in 0..64 {
        let r = h.read(64, 0)?;
        if r.is_empty() {
            break;
        }
        answered |= matches!(r[..], [0x14, 0x2C | 0x2D, ..]);
    }
    Ok(answered)
}

fn write(h: &mut dyn Hid, report: &report::Report, delay_ms: u64) -> Result<(), ModuleError> {
    h.write(report)?;
    h.delay_ms(delay_ms)
}

/// Sends the 57-byte pieces of `data`, skipping those equal to `sent`, and
/// returns how many went out.
fn stream(
    h: &mut dyn Hid,
    build: fn(usize, &[u8]) -> report::Report,
    data: &[u8],
    sent: Option<&[u8]>,
    delay_ms: u64,
) -> Result<u32, ModuleError> {
    let mut sent_now = 0;
    for (n, piece) in data.chunks(report::PAYLOAD_LEN).enumerate() {
        let from = n * report::PAYLOAD_LEN;
        if sent.is_some_and(|s| &s[from..from + piece.len()] == piece) {
            continue;
        }
        write(h, &build(n, piece), delay_ms)?;
        sent_now += 1;
    }
    Ok(sent_now)
}

fn finish(h: &mut dyn Hid) -> Result<(), ModuleError> {
    (0..3).try_for_each(|step| write(h, &report::finish(step), COMMAND_DELAY_MS))
}

impl MountainKeyboard {
    /// The complete "Custom" sequence, at upstream's pace.
    fn full(&mut self, h: &mut dyn Hid, next: &Buffers) -> Result<(), ModuleError> {
        write(h, &report::start(), COMMAND_DELAY_MS)?;
        stream(h, report::keys, &next.0, None, PACKET_DELAY_MS)?;
        finish(h)?;
        write(h, &report::start(), COMMAND_DELAY_MS)?;
        stream(h, report::edges, &next.1, None, PACKET_DELAY_MS)?;
        finish(h)?;
        self.ticks = 0;
        Ok(())
    }

    /// Notices a keyboard that used to answer colour packets and stopped.
    fn listen(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if drain(h)? {
            self.answers = self.answers.saturating_add(1);
            self.unanswered = 0;
        }
        if self.answers >= ANSWERS_KNOWN && self.unanswered >= LOST_LIMIT {
            return Err(frozen(format!(
                "the keyboard no longer answers: {} colour packets in a row",
                self.unanswered
            )));
        }
        Ok(())
    }

    /// Which of its lighting modes the keyboard shows; `None` without an answer.
    fn mode(&mut self, h: &mut dyn Hid) -> Result<Option<u8>, ModuleError> {
        self.listen(h)?;
        h.write(&report::state())?;
        Ok(answer(h, report::STATE_HEAD, STATE_MS)?.and_then(|r| r.get(report::MODE_AT).copied()))
    }

    fn check(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let mode = self.mode(h)?;
        if mode == Some(report::CUSTOM_MODE) {
            self.state_known = true;
            self.wrong = 0;
            return Ok(());
        }
        // A keyboard that never reported our mode uses another answer format.
        if !self.state_known {
            return Ok(());
        }
        self.wrong += 1;
        if self.wrong < STATE_LIMIT {
            return Ok(());
        }
        Err(frozen(match mode {
            Some(mode) => format!("the keyboard switched to its own lighting mode {mode}"),
            None => "the keyboard no longer answers".into(),
        }))
    }

    fn changes(
        &mut self,
        h: &mut dyn Hid,
        next: &Buffers,
        sent: &Buffers,
    ) -> Result<(), ModuleError> {
        if next == sent {
            self.resting = self.resting.saturating_add(1);
            if self.unproven && self.resting >= RESTING_FRAMES {
                stream(h, report::keys, &next.0, None, PACKET_DELAY_MS)?;
                stream(h, report::edges, &next.1, None, PACKET_DELAY_MS)?;
                self.unproven = false;
            }
            return Ok(());
        }
        self.resting = 0;
        let delay = if self.slow {
            PACKET_DELAY_MS
        } else {
            FAST_DELAY_MS
        };
        self.unproven |= !self.slow;
        self.unanswered += stream(h, report::keys, &next.0, Some(&sent.0), delay)?;
        self.unanswered += stream(h, report::edges, &next.1, Some(&sent.1), delay)?;
        self.listen(h)
    }
}

impl Module for MountainKeyboard {
    fn info(&self) -> ModuleInfo {
        ModuleInfo {
            id: MODULE_ID.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            family: "MountainKeyboardController".into(),
            api: MODULE_API,
        }
    }

    fn identify(&self, i: &InterfaceInfo) -> Identification {
        table::identify(i)
    }

    fn tick_interval_ms(&self) -> Option<u64> {
        Some(TICK_MS)
    }

    fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let Some(sent) = self.sent else {
            return Ok(());
        };
        self.check(h)?;
        self.ticks += 1;
        if self.ticks >= REFRESH_TICKS {
            self.full(h, &sent)?;
        }
        Ok(())
    }

    fn initialize(
        &mut self,
        i: &InterfaceInfo,
        h: &mut dyn Hid,
    ) -> Result<Capabilities, ModuleError> {
        let id = table::identify(i);
        if !id.supported {
            return Err(ModuleError::new(
                ErrorCode::Unsupported,
                id.reason.unwrap_or_else(|| "unsupported".into()),
            ));
        }
        *self = Self::default();
        // Upstream waits 200 ms after a mode change; one delay call allows 100.
        write(h, &report::select_custom(), 100)?;
        h.delay_ms(100)?;
        self.active = true;

        let leds: Vec<Led> = report::leds()
            .map(|&(name, _, x, y)| Led {
                name: name.into(),
                pos: (x, y),
            })
            .collect();
        let main = layout_table::KEYS.len() + report::ISO_KEYS.len();
        Ok(Capabilities {
            name: id.model.unwrap_or_else(|| "Mountain Everest".into()),
            kind: DeviceKind::Keyboard,
            layout: LedLayout {
                width: leds.iter().map(|l| l.pos.0).max().unwrap_or(0) + 1,
                height: leds.iter().map(|l| l.pos.1).max().unwrap_or(0) + 1,
                leds,
            },
            firmware: None,
            restore: Restore::LastFrame,
            zones: vec![
                Zone {
                    name: "Keys".into(),
                    leds: main,
                },
                Zone {
                    name: "Edge lights".into(),
                    leds: layout_table::EDGES.len(),
                },
            ],
        })
    }

    fn frame(&mut self, colors: &[Rgb], h: &mut dyn Hid) -> Result<(), ModuleError> {
        if !self.active || colors.len() != report::led_count() {
            return Err(ModuleError::new(
                ErrorCode::Protocol,
                "invalid Mountain Everest frame",
            ));
        }
        let next = report::buffers(colors);
        // Taken, not borrowed: after a failed write the next frame is a full one.
        match self.sent.take() {
            Some(sent) => match self.changes(h, &next, &sent) {
                Err(e)
                    if !self.slow
                        && e.code != ErrorCode::Disconnected
                        && self.unanswered < LOST_LIMIT =>
                {
                    self.slow = true;
                    h.delay_ms(RECOVERY_DELAY_MS)?;
                    self.full(h, &next)?;
                }
                result => result?,
            },
            None => self.full(h, &next)?,
        }
        self.sent = Some(next);
        Ok(())
    }

    fn shutdown(&mut self, color: Option<Rgb>, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let result = match color {
            Some(c) if self.active => self.frame(&vec![c; report::led_count()], h),
            _ => Ok(()),
        };
        self.active = false;
        result
    }
}

#[cfg(test)]
mod tests;
