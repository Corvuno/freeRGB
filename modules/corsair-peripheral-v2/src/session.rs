// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair V2 hardware-controller session for wired mice (1B1C:xxxx).
//!
//! Sequence and byte layouts come from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac:
//! `CorsairPeripheralV2Controller` constructor (PID lookup, light endpoint probe),
//! `CorsairPeripheralV2HardwareController` constructor and `SetLedsDirect`.
//!
//! This session is not yet connected to `identify()`: the device is not claimed as
//! supported. Its bytes are checked only by the simulation tests below.

use crate::protocol::{self, Packet, ADDR_LIGHTING_HW, LIGHT_CTRL1, LIGHT_CTRL2, WRITE_WIRED_ID};
use freergb_module_api::sdk::Hid;
use freergb_module_api::{ErrorCode, ModuleError};

/// One wired mouse from the upstream device table: PID and the total of its zone LEDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseSpec {
    pub name: &'static str,
    pub pid: u16,
    /// Sum of rows * cols over the device's zones, in upstream zone order.
    pub leds: usize,
}

/// Wired hardware-controller mice that upstream registers with the
/// `DetectCorsairV2HardwareControllers` handler and whose zones are all single or
/// linear (no matrix). Zone sizes come from `CorsairPeripheralV2Devices.cpp`.
pub const MICE: &[MouseSpec] = &[
    MouseSpec {
        name: "M75 Gaming Mouse",
        pid: 0x1BF0,
        leds: 2,
    }, // logo + scroll
    MouseSpec {
        name: "Dark Core RGB SE",
        pid: 0x1B4B,
        leds: 12,
    }, // 1+4+1+1+1+4
    MouseSpec {
        name: "Dark Core RGB Pro SE",
        pid: 0x1B7E,
        leds: 12,
    }, // 1+4+1+1+1+4
    MouseSpec {
        name: "Katar Pro",
        pid: 0x1B93,
        leds: 2,
    }, // scroll + DPI
    MouseSpec {
        name: "Katar Pro V2",
        pid: 0x1BBA,
        leds: 2,
    }, // scroll + DPI
    MouseSpec {
        name: "Katar Pro XT",
        pid: 0x1BAC,
        leds: 2,
    }, // scroll + DPI
    MouseSpec {
        name: "M65 RGB Ultra",
        pid: 0x1BB5,
        leds: 2,
    }, // logo + DPI
    MouseSpec {
        name: "Scimitar Elite RGB V2",
        pid: 0x1BE3,
        leds: 5,
    }, // logo, scroll, front R, side, front L
];

/// Look up a mouse by the PID the device reports.
pub fn spec_for_pid(pid: u32) -> Option<&'static MouseSpec> {
    MICE.iter().find(|m| u32::from(m.pid) == pid)
}

const READ_TIMEOUT_MS: i32 = 50; // CORSAIR_V2_TIMEOUT
const REPLY_LEN: usize = protocol::WRITE_SIZE;

fn proto(e: impl std::fmt::Display) -> ModuleError {
    ModuleError::new(ErrorCode::Protocol, e.to_string())
}

/// Send one write and read one reply. A timed-out read leaves the reply all zero,
/// as the upstream buffer does after its memset.
fn exchange(h: &mut dyn Hid, p: &Packet) -> Result<Vec<u8>, ModuleError> {
    h.write(p).map_err(proto)?;
    match h.read(REPLY_LEN, READ_TIMEOUT_MS) {
        Ok(r) => Ok(r),
        Err(_) => Ok(vec![0u8; REPLY_LEN]),
    }
}

/// `GetAddress`: returns the 32-bit value from reply bytes 3..=6, or `None` for a
/// protocol error (reply byte 2 non-zero).
fn get_address(h: &mut dyn Hid, write_cmd: u8, address: u8) -> Result<Option<u32>, ModuleError> {
    let r = exchange(h, &protocol::get_address(write_cmd, address))?;
    if r[2] > 0 {
        return Ok(None);
    }
    Ok(Some(
        (r[6] as u32) << 24 | (r[5] as u32) << 16 | (r[4] as u32) << 8 | r[3] as u32,
    ))
}

/// Read PID, then the device identity request (0x11). Returns the matching mouse.
pub fn open(h: &mut dyn Hid) -> Result<&'static MouseSpec, ModuleError> {
    let pid = get_address(h, WRITE_WIRED_ID, 0x12)?;
    // The 0x11 request is sent by the upstream constructor; its reply is not used.
    let _ = exchange(h, &protocol::get_address(WRITE_WIRED_ID, 0x11))?;
    pid.and_then(spec_for_pid)
        .ok_or_else(|| proto("reported PID is not in the wired mouse table"))
}

/// The light endpoint probe from the upstream constructor: start a transaction on
/// endpoint 2; if the device reports an error, use endpoint 1. Then stop.
pub fn probe_light_ctrl(h: &mut dyn Hid, write_cmd: u8) -> Result<u8, ModuleError> {
    let mut light_ctrl = LIGHT_CTRL2;
    let r = exchange(h, &protocol::start_transaction(write_cmd, 0, light_ctrl))?;
    if r[2] > 0 {
        light_ctrl = LIGHT_CTRL1;
        exchange(h, &protocol::start_transaction(write_cmd, 0, light_ctrl))?;
    }
    exchange(h, &protocol::stop_transaction(write_cmd, 0))?;
    Ok(light_ctrl)
}

/// Hardware-controller constructor: software render mode, then lighting control 0x5F.
pub fn enter_software_mode(h: &mut dyn Hid, write_cmd: u8) -> Result<(), ModuleError> {
    exchange(
        h,
        &protocol::set_render_mode(write_cmd, protocol::RENDER_MODE_SW),
    )?;
    exchange(h, &protocol::lighting_control(write_cmd, ADDR_LIGHTING_HW))?;
    Ok(())
}

/// `SetLedsDirect` for a mouse: colours in upstream zone order.
pub fn frame(
    h: &mut dyn Hid,
    spec: &MouseSpec,
    write_cmd: u8,
    light_ctrl: u8,
    colors: &[[u8; 3]],
) -> Result<(), ModuleError> {
    if colors.len() != spec.leds {
        return Err(proto("colour count does not match the device's LEDs"));
    }
    let data = match light_ctrl {
        LIGHT_CTRL1 => protocol::colour_blocks(colors),
        LIGHT_CTRL2 => protocol::triplets(colors),
        _ => return Err(proto("unknown light control endpoint")),
    };
    for p in protocol::set_leds(write_cmd, light_ctrl, &data) {
        h.write(&p).map_err(proto)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(pid: u16) -> &'static MouseSpec {
        MICE.iter().find(|m| m.pid == pid).unwrap()
    }

    /// Records every write and answers reads from a script of replies.
    struct Sim {
        writes: Vec<Vec<u8>>,
        replies: Vec<Vec<u8>>,
    }

    impl Hid for Sim {
        fn write(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
            self.writes.push(report.to_vec());
            Ok(report.len())
        }
        fn read(&mut self, _len: usize, _t: i32) -> Result<Vec<u8>, ModuleError> {
            if self.replies.is_empty() {
                Err(proto("timeout"))
            } else {
                Ok(self.replies.remove(0))
            }
        }
        fn send_feature(&mut self, _r: &[u8]) -> Result<usize, ModuleError> {
            panic!("not used by the V2 hardware path")
        }
        fn get_feature(&mut self, _p: &[u8], _l: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("not used by the V2 hardware path")
        }
    }

    fn reply(pid_bytes: Option<[u8; 4]>, result: u8) -> Vec<u8> {
        let mut r = vec![0u8; REPLY_LEN];
        r[2] = result;
        if let Some(b) = pid_bytes {
            r[3..7].copy_from_slice(&b);
        }
        r
    }

    /// PID 0x1BF0 as the device reports it: read[3]=0xF0, read[4]=0x1B.
    const M75_PID: u16 = 0x1BF0;
    const M75_PID_REPLY: [u8; 4] = [0xF0, 0x1B, 0, 0];

    #[test]
    fn open_reads_pid_then_identity_and_accepts_m75() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(Some(M75_PID_REPLY), 0), reply(None, 0)],
        };
        assert_eq!(open(&mut s).unwrap().pid, M75_PID);
        assert_eq!(s.writes.len(), 2);
        assert_eq!(&s.writes[0][..4], &[0, 8, 0x02, 0x12]);
        assert_eq!(&s.writes[1][..4], &[0, 8, 0x02, 0x11]);
    }

    #[test]
    fn open_rejects_another_pid() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(Some([0x9E, 0x1B, 0, 0]), 0), reply(None, 0)],
        };
        assert!(open(&mut s).is_err());
    }

    #[test]
    fn probe_keeps_endpoint2_when_it_answers_cleanly() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(None, 0), reply(None, 0)],
        };
        assert_eq!(
            probe_light_ctrl(&mut s, WRITE_WIRED_ID).unwrap(),
            LIGHT_CTRL2
        );
        assert_eq!(s.writes.len(), 2);
        assert_eq!(&s.writes[0][..5], &[0, 8, 0x0D, 0, 34]); // start on endpoint 2
        assert_eq!(&s.writes[1][..5], &[0, 8, 0x05, 0x01, 0]); // stop
    }

    #[test]
    fn probe_falls_back_to_endpoint1_on_error() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(None, 1), reply(None, 0), reply(None, 0)],
        };
        assert_eq!(
            probe_light_ctrl(&mut s, WRITE_WIRED_ID).unwrap(),
            LIGHT_CTRL1
        );
        assert_eq!(s.writes.len(), 3);
        assert_eq!(&s.writes[1][..5], &[0, 8, 0x0D, 0, 1]); // retry start on endpoint 1
    }

    #[test]
    fn enter_software_mode_sends_mode_then_lighting_0x5f() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(None, 0), reply(None, 0)],
        };
        enter_software_mode(&mut s, WRITE_WIRED_ID).unwrap();
        assert_eq!(&s.writes[0][..6], &[0, 8, 0x01, 0x03, 0, 0x02]);
        assert_eq!(&s.writes[1][..6], &[0, 8, 0x02, 0x5F, 0, 0]);
    }

    #[test]
    fn frame_endpoint2_writes_triplets_inside_transaction() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![],
        };
        frame(
            &mut s,
            spec(M75_PID),
            WRITE_WIRED_ID,
            LIGHT_CTRL2,
            &[[1, 2, 3], [4, 5, 6]],
        )
        .unwrap();
        // start, block 1 (8 bytes of data), stop
        assert_eq!(s.writes.len(), 3);
        assert_eq!(&s.writes[0][..5], &[0, 8, 0x0D, 0, 34]);
        assert_eq!(&s.writes[1][8..16], &[0x12, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(&s.writes[2][..5], &[0, 8, 0x05, 0x01, 0]);
    }

    #[test]
    fn frame_endpoint1_writes_colour_blocks() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![],
        };
        frame(
            &mut s,
            spec(M75_PID),
            WRITE_WIRED_ID,
            LIGHT_CTRL1,
            &[[1, 2, 3], [4, 5, 6]],
        )
        .unwrap();
        // blocks: reds [1,4], greens [2,5], blues [3,6]
        assert_eq!(&s.writes[1][8..14], &[1, 4, 2, 5, 3, 6]);
    }

    #[test]
    fn every_listed_mouse_opens_and_frames_with_its_led_count() {
        for m in MICE {
            let pid = u32::from(m.pid);
            let b = [(pid & 0xFF) as u8, (pid >> 8) as u8, 0, 0];
            let mut s = Sim {
                writes: vec![],
                replies: vec![reply(Some(b), 0), reply(None, 0)],
            };
            assert_eq!(open(&mut s).unwrap(), m, "{}", m.name);
            let colors = vec![[7u8, 8, 9]; m.leds];
            let mut f = Sim {
                writes: vec![],
                replies: vec![],
            };
            frame(&mut f, m, WRITE_WIRED_ID, LIGHT_CTRL2, &colors).unwrap();
            // Block header length is 3 * leds + 2 in triplet mode.
            assert_eq!(f.writes[1][4] as usize, 3 * m.leds + 2, "{}", m.name);
        }
    }

    #[test]
    fn frame_rejects_wrong_colour_count_without_io() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![],
        };
        assert!(frame(
            &mut s,
            spec(M75_PID),
            WRITE_WIRED_ID,
            LIGHT_CTRL2,
            &[[0, 0, 0]]
        )
        .is_err());
        assert!(s.writes.is_empty());
    }
}
