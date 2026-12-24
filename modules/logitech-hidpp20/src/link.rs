// SPDX-License-Identifier: GPL-2.0-or-later
//! HID++ 2.0 request/response over long reports (`SendAcked`, `SendStandard`).
use freergb_module_api::sdk::Hid;
use freergb_module_api::ModuleError;

pub const LONG_LEN: usize = 20;
/// Marks our requests, so answers to other programs are not taken for ours.
pub const SOFTWARE_ID: u8 = 0x07;
/// Device index of a mouse that is connected by cable.
pub const WIRED_INDEX: u8 = 0xFF;
const BUSY: u8 = 0x08;
/// Each read holds the daemon's HID gate, so waiting is cut into short slices.
const SLICE_MS: i32 = 10;
/// A frame is latched only once its colours are staged, so "busy" is normal
/// there and is asked again without counting as a lost request.
const BUSY_RETRIES: usize = 20;
/// Short, so that another program that paints without pause does not always get
/// to the mouse before us.
const BUSY_DELAY_MS: u64 = 3;

/// How often a request is sent and how long each answer may take.
#[derive(Clone, Copy)]
pub struct Patience {
    pub attempts: usize,
    pub slices: usize,
}
pub const PROBE: Patience = Patience {
    attempts: 1,
    slices: 10,
};
/// Once a second; a single lost packet must not look like a sleeping mouse.
pub const CHECK: Patience = Patience {
    attempts: 2,
    slices: 8,
};
pub const SETUP: Patience = Patience {
    attempts: 3,
    slices: 20,
};
pub const FRAME: Patience = Patience {
    attempts: 3,
    slices: 8,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Data([u8; 16]),
    /// The device refused the request with this HID++ error code.
    Refused(u8),
    /// Asleep, switched off, out of range or not paired.
    Silent,
}

impl Answer {
    pub fn data(self) -> Option<[u8; 16]> {
        match self {
            Answer::Data(d) => Some(d),
            _ => None,
        }
    }
}

/// Unrequested reports from the mouse that matter for lighting.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Events {
    /// Latest `onUserActivity`: `Some(false)` idle, `Some(true)` in use again.
    pub activity: Option<bool>,
    /// The wireless link came back; the mouse has forgotten our settings.
    pub reconnected: bool,
    /// Another program, such as G HUB, may have painted over our colours.
    pub overpainted: bool,
    /// It has set an effect, taken the lighting or switched the profile. Any of
    /// these can hide the colours of single LEDs.
    pub taken: bool,
}

#[derive(Default, Debug)]
pub struct Link {
    pub index: u8,
    pub rgb: u8,
    pub per_led: u8,
    pub wireless_status: u8,
    pub profiles: u8,
    pub events: Events,
    /// Our own requests whose answer may still arrive late.
    pub late: u32,
}

enum Report {
    Answer(Answer),
    Other,
    Nothing,
}

impl Link {
    fn read(
        &mut self,
        h: &mut dyn Hid,
        waiting_for: Option<(u8, u8)>,
        timeout_ms: i32,
    ) -> Result<Report, ModuleError> {
        let r = h.read(64, timeout_ms)?;
        if r.is_empty() {
            return Ok(Report::Nothing);
        }
        if r.len() < 6 || !matches!(r[0], 0x10 | 0x11) || r[1] != self.index {
            return Ok(Report::Other);
        }
        let ours = |feature: u8, function: u8| waiting_for == Some((feature, function));
        // HID++ 2.0 error (0xFF) and the receiver's HID++ 1.0 error (0x8F).
        if matches!(r[2], 0xFF | 0x8F) {
            return Ok(match ours(r[3], r[4]) {
                true if r[2] == 0x8F => Report::Answer(Answer::Silent),
                true => Report::Answer(Answer::Refused(r[5])),
                false => Report::Other,
            });
        }
        if ours(r[2], r[3]) {
            let mut data = [0; 16];
            let n = (r.len() - 4).min(16);
            data[..n].copy_from_slice(&r[4..4 + n]);
            return Ok(Report::Answer(Answer::Data(data)));
        }
        let function = r[3] & 0xF0;
        match r[3] & 0x0F {
            // Another program may use our id as well; only an answer that we
            // still expect is certainly ours.
            SOFTWARE_ID if self.late > 0 => self.late -= 1,
            // Events carry software id 0.
            0 if self.rgb != 0 && r[2] == self.rgb && function == 0x10 => {
                self.events.activity = Some(r[4] != 0);
            }
            0 if self.wireless_status != 0 && r[2] == self.wireless_status && function == 0 => {
                self.events.reconnected = true;
            }
            0 => {}
            // The mouse's answers to other programs reach us too. Power commands
            // are left out: taking over on those would keep the mouse awake.
            _ if self.rgb != 0 && r[2] == self.rgb => {
                // Asking who holds the lighting (0x50 with 0) changes nothing.
                let taken = function == 0x10 || (function == 0x50 && r[4] != 0);
                self.events.taken |= taken;
                self.events.overpainted |= taken;
            }
            _ if self.per_led != 0 && r[2] == self.per_led => {
                self.events.overpainted |= function != 0;
            }
            // Set mode and set profile; the mouse then loads other lighting.
            _ if self.profiles != 0 && r[2] == self.profiles => {
                self.events.taken |= matches!(function, 0x10 | 0x30);
            }
            _ => {}
        }
        Ok(Report::Other)
    }

    /// Collects reports that arrived since the last request.
    pub fn drain(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        for _ in 0..32 {
            if let Report::Nothing = self.read(h, None, 0)? {
                break;
            }
        }
        Ok(())
    }

    /// `Err` only when the USB handle itself fails; a silent mouse is an answer.
    pub fn request(
        &mut self,
        h: &mut dyn Hid,
        feature: u8,
        function: u8,
        data: &[u8],
        patience: Patience,
    ) -> Result<Answer, ModuleError> {
        self.drain(h)?;
        let mut report = [0; LONG_LEN];
        let function = function | SOFTWARE_ID;
        report[..4].copy_from_slice(&[0x11, self.index, feature, function]);
        report[4..4 + data.len()].copy_from_slice(data);
        let mut last = Answer::Silent;
        let (mut lost, mut busy) = (0, 0);
        while lost < patience.attempts && busy <= BUSY_RETRIES {
            h.write(&report)?;
            last = Answer::Silent;
            let mut quiet = 0;
            // Mouse and receiver chatter must not keep us here for ever.
            for _ in 0..patience.slices + 64 {
                match self.read(h, Some((feature, function)), SLICE_MS)? {
                    Report::Answer(Answer::Refused(BUSY)) => {
                        last = Answer::Refused(BUSY);
                        busy += 1;
                        h.delay_ms(BUSY_DELAY_MS)?;
                        break;
                    }
                    Report::Answer(answer) => return Ok(answer),
                    Report::Other => {}
                    Report::Nothing => {
                        quiet += 1;
                        if quiet >= patience.slices {
                            break;
                        }
                    }
                }
            }
            if last == Answer::Silent {
                lost += 1;
                self.late = (self.late + 1).min(8);
            }
        }
        Ok(last)
    }
}
