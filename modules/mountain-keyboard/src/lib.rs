// SPDX-License-Identifier: GPL-2.0-or-later
//! Mountain Everest keyboard: direct colours for keys, numpad and edge lights.
//!
//! The first frame goes out as OpenRGB's "Custom" mode does (start, colours,
//! finish), later ones as its "Direct" mode: only the packets that changed.
//! Those follow each other faster than upstream's 5 ms, because ten of them had
//! to fit in one frame; see [`FAST_DELAY_MS`].
//! Every ten seconds the module asks which lighting the keyboard shows. A keyboard
//! takes packets even when it no longer shows them, so without that question a
//! frozen one looks healthy. A fault makes the service connect it anew.
//! Frames read nothing otherwise: every read waits for its turn on the USB gate that
//! all devices share, and one read per packet would halve the frame rate.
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

pub const MODULE_ID: &str = "mountain-keyboard";
const PACKET_DELAY_MS: u64 = 5;
const COMMAND_DELAY_MS: u64 = 10;
/// Pause between the packets of a running effect. Not from upstream: a write
/// already waits until the keyboard has taken the packet. If one fails, the
/// module returns to upstream's pace; colours that come to rest are sent again
/// at that pace, so a packet the keyboard dropped does not stay visible. The
/// first change after a rest also takes that pace: it has no frame rate to keep.
const FAST_DELAY_MS: u64 = 1;
const TICK_MS: u64 = 1000;
/// Ticks between two state questions while all is well; after a wrong answer the
/// next tick asks again.
const QUESTION_TICKS: u32 = 10;
/// Packets of the complete sequence.
const FULL_PACKETS: u32 = 18;
/// The system keeps this many unread reports. The keyboard may answer every packet, so
/// they are usually full of old answers.
const QUEUE: usize = 64;
/// Colour packets after a question before a running effect looks for the answer. Their
/// answers push the old ones out of the full queue, which saves reading those, and they
/// are too few to push out the answer itself.
const PASSED_PACKETS: u32 = 48;
/// Reports a tick reads at most; the rest waits for the next one. A full queue at once
/// would hold up the lights for more than a third of a second.
const TICK_READS: usize = 16;
/// Ticks at the slow pace after a failed packet; doubles with every further failure.
const SLOW_TICKS: u32 = 60;
const MAX_SLOW_TICKS: u32 = 3840;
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
    /// Ticks left at the slow pace, because the keyboard failed at the fast one.
    slow: u32,
    /// Length of the last slow stretch.
    slow_length: u32,
    /// Packets went out at the fast pace since the last complete slow frame.
    unproven: bool,
    resting: u32,
    /// Packets sent since a state question that is still open.
    question: Option<u32>,
    /// The open question replaces one whose answer got lost among others.
    repeated: bool,
    /// Ticks since the last settled question.
    quiet: u32,
    /// The keyboard reported our lighting mode once, so its state can be trusted.
    state_known: bool,
    /// State questions in a row without the right answer.
    wrong: u32,
    ticks: u32,
}

fn frozen(message: String) -> ModuleError {
    ModuleError::new(ErrorCode::Timeout, message)
}

/// What the unread reports hold.
enum Answer {
    Mode(u8),
    /// Answers to other packets only.
    Others,
    Silence,
    /// The limit came before the end of the queue.
    Unfinished,
}

/// Reads until the answer to the state question. Key presses and answers to other
/// packets and programs arrive here too.
fn answer(h: &mut dyn Hid, limit: usize) -> Result<Answer, ModuleError> {
    let mut others = false;
    for n in 0..=QUEUE {
        if n == limit {
            return Ok(Answer::Unfinished);
        }
        let r = h.read(64, 0)?;
        if r.is_empty() {
            break;
        }
        if r.starts_with(&report::STATE_HEAD) {
            if let Some(mode) = r.get(report::MODE_AT) {
                return Ok(Answer::Mode(*mode));
            }
        }
        others |= r.starts_with(&[0x14]);
    }
    Ok(if others {
        Answer::Others
    } else {
        Answer::Silence
    })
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
        self.passed(FULL_PACKETS);
        Ok(())
    }

    /// Counts packets whose answers queue up behind that to an open question.
    fn passed(&mut self, packets: u32) {
        if let Some(passed) = &mut self.question {
            *passed += packets;
        }
    }

    fn ask(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        h.write(&report::state())?;
        self.question = Some(0);
        Ok(())
    }

    /// Looks for the answer to the open question in up to `limit` reports.
    fn settle(&mut self, h: &mut dyn Hid, limit: usize) -> Result<(), ModuleError> {
        let answer = answer(h, limit)?;
        if matches!(answer, Answer::Unfinished) {
            return Ok(());
        }
        self.question = None;
        self.quiet = 0;
        if matches!(answer, Answer::Others) && !self.repeated {
            // A full queue may have dropped the answer. It is empty now.
            self.repeated = true;
            return self.ask(h);
        }
        self.repeated = false;
        let message = match answer {
            Answer::Mode(report::CUSTOM_MODE) => {
                self.state_known = true;
                self.wrong = 0;
                return Ok(());
            }
            Answer::Others | Answer::Unfinished => return Ok(()),
            Answer::Mode(mode) => format!("the keyboard switched to its own lighting mode {mode}"),
            Answer::Silence => "the keyboard no longer answers".into(),
        };
        // A keyboard that never reported our mode uses another answer format.
        if !self.state_known {
            return Ok(());
        }
        self.wrong += 1;
        if self.wrong < STATE_LIMIT {
            return Ok(());
        }
        Err(frozen(message))
    }

    /// Asks when it is time, and settles a question that no running effect settled.
    fn check(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        if self.question.is_some() {
            return self.settle(h, TICK_READS);
        }
        self.quiet += 1;
        if self.quiet >= QUESTION_TICKS || self.wrong > 0 {
            self.ask(h)?;
        }
        Ok(())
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
                let packets = stream(h, report::keys, &next.0, None, PACKET_DELAY_MS)?
                    + stream(h, report::edges, &next.1, None, PACKET_DELAY_MS)?;
                self.passed(packets);
                self.unproven = false;
            }
            return Ok(());
        }
        let slow = self.slow > 0 || self.resting >= RESTING_FRAMES;
        self.resting = 0;
        let delay = if slow { PACKET_DELAY_MS } else { FAST_DELAY_MS };
        self.unproven |= !slow;
        let packets = stream(h, report::keys, &next.0, Some(&sent.0), delay)?
            + stream(h, report::edges, &next.1, Some(&sent.1), delay)?;
        self.passed(packets);
        if self.question.is_some_and(|passed| passed >= PASSED_PACKETS) {
            return self.settle(h, usize::MAX);
        }
        Ok(())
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
        self.slow = self.slow.saturating_sub(1);
        self.ticks += 1;
        // Its answers could push out that to an open question.
        if self.ticks >= REFRESH_TICKS && self.question.is_none() {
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
                    leds: layout_table::KEYS.len(),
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
                    if self.slow == 0
                        && e.code != ErrorCode::Disconnected
                        && self.wrong < STATE_LIMIT =>
                {
                    self.slow_length = (2 * self.slow_length).clamp(SLOW_TICKS, MAX_SLOW_TICKS);
                    self.slow = self.slow_length;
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
