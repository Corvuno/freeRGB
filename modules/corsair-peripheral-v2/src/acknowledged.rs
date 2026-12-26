// SPDX-License-Identifier: GPL-2.0-or-later
//! Session for the K70 CORE RGB TKL (1B1C:2B01), which acknowledges every packet.
//!
//! The packets are those of OpenRGB's hardware controller. The order and the
//! pauses follow the K70 CORE session in `freergb-protocols::corsair_bragi`:
//! on that keyboard, sending without waiting for each acknowledgement hung the
//! vendor interface until it was plugged in again (`docs/PROTOCOLS.md`). The TKL
//! is assumed to behave like its full-size sibling. Simulated only.

use crate::matrix_layouts::MatrixLayout;
use crate::protocol::{self, Packet, LIGHT_CTRL1, LIGHT_CTRL2, WRITE_WIRED_ID as WIRED};
use crate::session;
use freergb_module_api::sdk::Hid;
use freergb_module_api::{ErrorCode, ModuleError};

pub const K70_CORE_TKL_PID: u16 = 0x2B01;

const LIGHTING: u8 = 0;
const BACKGROUND: u8 = 1;
const AUXILIARY: u8 = 2;
const ADDR_MODE: u8 = protocol::VALUE_MODE;
/// Error code of `CMD_CHECK_HANDLE` for a handle that is not open.
const HANDLE_CLOSED: u8 = 3;

const ACK_TIMEOUT_MS: i32 = 500;
/// Reports of other commands (key events) skipped while waiting for an answer.
const MAX_OTHER_REPORTS: usize = 8;
const PAUSE_CONTROL_MS: u64 = 10;
const PAUSE_FIRST_BLOCK_MS: u64 = 3;
const PAUSE_NEXT_BLOCK_MS: u64 = 1;
/// The mode is checked on every module tick (5 s), a ping goes out every 50 s.
const TICKS_PER_PING: u64 = 50_000 / crate::TICK_MS;

fn proto(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// Error byte and value of the answer to one packet.
struct Answer {
    error: u8,
    value: u32,
}

impl Answer {
    fn ok(self, what: &str) -> Result<u32, ModuleError> {
        match self.error {
            0 => Ok(self.value),
            code => Err(proto(format!("{what} failed with error {code}"))),
        }
    }
}

/// Writes one packet and waits for the report that echoes its command. Without
/// an answer nothing more may be sent, so that is an error and ends the session.
fn transact(h: &mut dyn Hid, p: &Packet) -> Result<Answer, ModuleError> {
    let command = p[2];
    let (before, after) = match command {
        protocol::CMD_BLK_W1 => (0, PAUSE_FIRST_BLOCK_MS),
        protocol::CMD_BLK_WN => (0, PAUSE_NEXT_BLOCK_MS),
        _ => (PAUSE_CONTROL_MS, PAUSE_CONTROL_MS),
    };
    if before > 0 {
        h.delay_ms(before)?;
    }
    h.write(p)?;
    h.delay_ms(after)?;
    for _ in 0..MAX_OTHER_REPORTS {
        let r = h.read(protocol::WRITE_SIZE, ACK_TIMEOUT_MS)?;
        if r.is_empty() {
            break;
        }
        if r.len() >= 6 && r[1] == command {
            return Ok(Answer {
                error: r[2],
                value: u32::from_le_bytes([r[3], r[4], r[5], 0]),
            });
        }
    }
    Err(ModuleError::new(
        ErrorCode::Timeout,
        format!("keyboard did not acknowledge command {command:#04x}"),
    ))
}

fn get(h: &mut dyn Hid, address: u8) -> Result<u32, ModuleError> {
    transact(h, &protocol::get_address(WIRED, address))?.ok("reading a value")
}

fn set_mode(h: &mut dyn Hid, mode: u8) -> Result<(), ModuleError> {
    transact(h, &protocol::set_render_mode(WIRED, mode))?.ok("setting the mode")?;
    Ok(())
}

fn close_if_open(h: &mut dyn Hid, handle: u8) -> Result<(), ModuleError> {
    if transact(h, &protocol::check_handle(WIRED, handle))?.error != HANDLE_CLOSED {
        transact(h, &protocol::stop_transaction(WIRED, handle))?.ok("closing a handle")?;
    }
    Ok(())
}

fn open_handle(h: &mut dyn Hid, handle: u8, endpoint: u8) -> Result<Answer, ModuleError> {
    transact(h, &protocol::start_transaction(WIRED, handle, endpoint))
}

#[derive(Debug, Clone)]
pub struct Session {
    pub layout: &'static MatrixLayout,
    endpoint: u8,
    last_frame: Option<Vec<[u8; 3]>>,
    ticks: u64,
}

impl Session {
    pub fn open(h: &mut dyn Hid) -> Result<Self, ModuleError> {
        transact(h, &protocol::ping(WIRED))?.ok("ping")?;
        if get(h, 0x12)? != u32::from(K70_CORE_TKL_PID) {
            return Err(proto("keyboard reports another product id"));
        }
        // An unreadable layout counts as ANSI, as in OpenRGB.
        let layout = session::layout_name(
            transact(h, &protocol::get_address(WIRED, 0x41))?
                .ok("")
                .ok(),
        );
        let layout = session::matrix_layout_named(K70_CORE_TKL_PID, layout)
            .ok_or_else(|| proto("no key table for this layout"))?;
        for handle in [LIGHTING, BACKGROUND, AUXILIARY] {
            close_if_open(h, handle)?;
        }
        if get(h, ADDR_MODE)? != u32::from(protocol::RENDER_MODE_SW) {
            set_mode(h, protocol::RENDER_MODE_SW)?;
        }
        let endpoint = if open_handle(h, BACKGROUND, LIGHT_CTRL2)?.error == 0 {
            transact(h, &protocol::stop_transaction(WIRED, BACKGROUND))?.ok("closing a handle")?;
            LIGHT_CTRL2
        } else {
            LIGHT_CTRL1
        };
        open_handle(h, LIGHTING, endpoint)?.ok("opening the lighting handle")?;
        Ok(Self {
            layout,
            endpoint,
            last_frame: None,
            ticks: 0,
        })
    }

    fn reopen(&self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        close_if_open(h, LIGHTING)?;
        open_handle(h, LIGHTING, self.endpoint)?.ok("opening the lighting handle")?;
        Ok(())
    }

    /// Sends the colour blocks. False when the keyboard refused one.
    fn send(&self, h: &mut dyn Hid, colors: &[[u8; 3]]) -> Result<bool, ModuleError> {
        let buffer = session::matrix_buffer(self.layout, colors)?;
        let data = if self.endpoint == LIGHT_CTRL2 {
            protocol::triplets(&buffer)
        } else {
            protocol::colour_blocks(&buffer)
        };
        for p in protocol::block_packets(WIRED, &data) {
            if transact(h, &p)?.error != 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn frame(&mut self, h: &mut dyn Hid, colors: &[[u8; 3]]) -> Result<(), ModuleError> {
        if !self.send(h, colors)? {
            // The keyboard may close the handle by itself; reopen it once.
            self.reopen(h)?;
            if !self.send(h, colors)? {
                return Err(proto("keyboard refused the colours"));
            }
        }
        self.last_frame = Some(colors.to_vec());
        Ok(())
    }

    pub fn tick(&mut self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        self.ticks += 1;
        if self.ticks.is_multiple_of(TICKS_PER_PING) {
            transact(h, &protocol::ping(WIRED))?.ok("ping")?;
        }
        if get(h, ADDR_MODE)? != u32::from(protocol::RENDER_MODE_SW) {
            set_mode(h, protocol::RENDER_MODE_SW)?;
            self.reopen(h)?;
            if let Some(last) = self.last_frame.take() {
                self.frame(h, &last)?;
            }
        }
        Ok(())
    }

    pub fn close(self, h: &mut dyn Hid) -> Result<(), ModuleError> {
        let closed = close_if_open(h, LIGHTING);
        if closed.as_ref().is_err_and(|e| e.code == ErrorCode::Timeout) {
            return closed;
        }
        set_mode(h, protocol::RENDER_MODE_HW)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A K70 CORE TKL that hangs when a packet arrives before the previous
    /// answer was read, like the real K70 CORE.
    pub(crate) struct Keyboard {
        pub writes: Vec<Vec<u8>>,
        pending: Vec<Vec<u8>>,
        pub mode: u8,
        open: [Option<u8>; 3],
        pub layout: u8,
        pub has_triplet_endpoint: bool,
        pub silent: bool,
        pub delays: Vec<u64>,
    }

    impl Keyboard {
        pub(crate) fn new(layout: u8) -> Self {
            Self {
                writes: vec![],
                pending: vec![],
                mode: 1,
                open: [None, Some(1), None],
                layout,
                has_triplet_endpoint: true,
                silent: false,
                delays: vec![],
            }
        }
        fn answer(&mut self, p: &[u8]) -> Vec<u8> {
            let mut r = vec![0u8; 64];
            r[1] = p[2];
            match p[2] {
                0x01 => self.mode = p[5],
                0x02 => match p[3] {
                    0x03 => r[3] = self.mode,
                    0x12 => r[3..5].copy_from_slice(&[0x01, 0x2B]),
                    0x41 => r[3] = self.layout,
                    _ => r[2] = 5,
                },
                0x05 => {
                    r[2] = if self.open[p[4] as usize].take().is_some() {
                        0
                    } else {
                        6
                    }
                }
                0x06 | 0x07 => {
                    r[2] = if self.open[p[3] as usize].is_some() {
                        0
                    } else {
                        3
                    }
                }
                0x09 => {
                    r[2] = if self.open[p[3] as usize].is_some() {
                        0
                    } else {
                        3
                    }
                }
                0x0D => {
                    if p[4] == 34 && !self.has_triplet_endpoint {
                        r[2] = 3;
                    } else {
                        self.open[p[3] as usize] = Some(p[4]);
                    }
                }
                0x12 => {}
                other => panic!("unknown command {other:#04x}"),
            }
            r
        }
    }

    impl Hid for Keyboard {
        fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
            self.delays.push(ms);
            Ok(())
        }
        fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
            assert!(self.pending.is_empty(), "previous answer was not read");
            assert_eq!((p.len(), p[0], p[1]), (65, 0, 8));
            self.writes.push(p.to_vec());
            if !self.silent {
                // A key event arrives before the answer.
                self.pending.push(vec![0, 0xEE, 0, 0, 0, 0, 0, 0]);
                let r = self.answer(p);
                self.pending.push(r);
            }
            Ok(p.len())
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            Ok(if self.pending.is_empty() {
                vec![]
            } else {
                self.pending.remove(0)
            })
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }

    fn commands(k: &Keyboard) -> Vec<u8> {
        k.writes.iter().map(|w| w[2]).collect()
    }

    #[test]
    fn opens_without_writing_anything_but_the_mode() {
        let mut k = Keyboard::new(2);
        let s = Session::open(&mut k).unwrap();
        assert_eq!(s.layout.layout, "ISO");
        assert_eq!(s.endpoint, LIGHT_CTRL2);
        assert_eq!(k.open, [Some(34), None, None]);
        // Ping, product, layout, three handles (one was open), mode, probe, open.
        assert_eq!(commands(&k), [0x12, 2, 2, 9, 9, 5, 9, 2, 1, 0x0D, 5, 0x0D]);
        for w in k.writes.iter().filter(|w| w[2] == 1) {
            assert_eq!(&w[..7], &[0, 8, 1, 3, 0, 2, 0]);
        }
    }

    #[test]
    fn a_frame_is_seven_acknowledged_packets_with_pauses() {
        let mut k = Keyboard::new(1);
        let mut s = Session::open(&mut k).unwrap();
        k.writes.clear();
        k.delays.clear();
        let colors = vec![[1, 2, 3]; s.layout.led_values.len()];
        s.frame(&mut k, &colors).unwrap();
        assert_eq!(commands(&k), [6, 7, 7, 7, 7, 7, 7]);
        // 123 slots of three bytes and the two-byte prefix: 371 bytes.
        assert_eq!(&k.writes[0][3..10], &[0, 0x73, 0x01, 0, 0, 0x12, 0]);
        assert_eq!(k.delays, [3, 1, 1, 1, 1, 1, 1]);
        let first = usize::from(s.layout.led_values[0]);
        let mut data = k.writes[0][8..].to_vec();
        k.writes[1..].iter().for_each(|w| data.extend(&w[4..]));
        assert_eq!(&data[2 + first * 3..5 + first * 3], &[1, 2, 3]);
    }

    #[test]
    fn the_planar_endpoint_is_used_when_the_other_is_missing() {
        let mut k = Keyboard::new(1);
        k.has_triplet_endpoint = false;
        let mut s = Session::open(&mut k).unwrap();
        assert_eq!(k.open[0], Some(1));
        k.writes.clear();
        let colors = vec![[1, 2, 3]; s.layout.led_values.len()];
        s.frame(&mut k, &colors).unwrap();
        assert_eq!(&k.writes[0][4..6], &[0x71, 0x01]);
    }

    #[test]
    fn a_closed_handle_is_reopened_once() {
        let mut k = Keyboard::new(1);
        let mut s = Session::open(&mut k).unwrap();
        k.open[0] = None;
        k.writes.clear();
        let colors = vec![[0; 3]; s.layout.led_values.len()];
        s.frame(&mut k, &colors).unwrap();
        assert_eq!(commands(&k), [6, 9, 0x0D, 6, 7, 7, 7, 7, 7, 7]);
    }

    #[test]
    fn a_missing_answer_stops_at_once() {
        let mut k = Keyboard::new(1);
        let mut s = Session::open(&mut k).unwrap();
        k.writes.clear();
        k.silent = true;
        let colors = vec![[0; 3]; s.layout.led_values.len()];
        let e = s.frame(&mut k, &colors).unwrap_err();
        assert_eq!(e.code, ErrorCode::Timeout);
        assert_eq!(k.writes.len(), 1);
        assert!(s.close(&mut k).is_err());
        assert_eq!(k.writes.len(), 2);
    }

    #[test]
    fn ticks_ping_every_fifty_seconds_and_restore_software_mode() {
        let mut k = Keyboard::new(1);
        let mut s = Session::open(&mut k).unwrap();
        let colors = vec![[9; 3]; s.layout.led_values.len()];
        s.frame(&mut k, &colors).unwrap();
        k.writes.clear();
        for _ in 0..10 {
            s.tick(&mut k).unwrap();
        }
        assert_eq!(commands(&k), [2, 2, 2, 2, 2, 2, 2, 2, 2, 0x12, 2]);
        k.writes.clear();
        k.mode = 1;
        s.tick(&mut k).unwrap();
        assert_eq!(commands(&k), [2, 1, 9, 5, 0x0D, 6, 7, 7, 7, 7, 7, 7]);
        assert_eq!(k.mode, 2);
        s.close(&mut k).unwrap();
        assert_eq!((k.mode, k.open[0]), (1, None));
    }
}
