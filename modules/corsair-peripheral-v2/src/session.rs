// SPDX-License-Identifier: GPL-2.0-or-later
//! Corsair V2 hardware-controller session for wired mice (1B1C:xxxx).
//!
//! Sequence and byte layouts come from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac:
//! `CorsairPeripheralV2Controller` constructor (PID lookup, light endpoint probe),
//! `CorsairPeripheralV2HardwareController` constructor and `SetLedsDirect`.
//!
//! This session is not yet connected to `identify()`: the device is not claimed as
//! supported. Its bytes are checked only by the simulation tests below.

use crate::matrix_layouts::{MatrixLayout, MATRIX_LAYOUTS};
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
        name: "M75 Wireless (wired)",
        pid: 0x1BF1,
        leds: 2,
    }, // logo + bottom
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

/// Read PID, then the device identity request (0x11). Returns the PID of a
/// device in the mouse or linear keyboard tables.
pub fn open(h: &mut dyn Hid) -> Result<u16, ModuleError> {
    let pid = get_address(h, WRITE_WIRED_ID, 0x12)?;
    let write_cmd = pid
        .and_then(|p| u16::try_from(p).ok())
        .map_or(WRITE_WIRED_ID, write_cmd_for);
    // The 0x11 request is sent by the upstream constructor; its reply is not used.
    let _ = exchange(h, &protocol::get_address(write_cmd, 0x11))?;
    pid.filter(|p| leds_for_pid(*p).is_some())
        .map(|p| p as u16)
        .ok_or_else(|| proto("reported PID is not in the simulated device tables"))
}

/// LED count for a PID in either table.
pub fn leds_for_pid(pid: u32) -> Option<usize> {
    MICE.iter()
        .find(|m| u32::from(m.pid) == pid)
        .map(|m| m.leds)
        .or_else(|| {
            let pid = u16::try_from(pid).ok()?;
            software_device(pid).map(|d| d.leds)
        })
        .or_else(|| {
            LINEAR_KEYBOARDS
                .iter()
                .find(|k| u32::from(k.pid) == pid)
                .map(|k| k.leds)
        })
        .or_else(|| {
            let pid = u16::try_from(pid).ok()?;
            matrix_layout(pid).map(|l| l.led_values.len())
        })
}

/// The ANSI layout of a K70 matrix keyboard. The module has no layout setting
/// yet, so ANSI is the default, as in OpenRGB.
pub fn matrix_layout(pid: u16) -> Option<&'static MatrixLayout> {
    matrix_layout_named(pid, "ANSI")
}

/// The table for one PID and layout name ("ANSI", "ISO" or "JIS").
pub fn matrix_layout_named(pid: u16, layout: &str) -> Option<&'static MatrixLayout> {
    MATRIX_LAYOUTS
        .iter()
        .find(|l| l.pid == pid && l.layout == layout)
}

/// `GetKeyboardLayout` (`GetAddress(0x41)`): 2 is ISO, 4 is JIS. ANSI, ABNT (3),
/// an unknown value and a protocol error all map to ANSI, as in
/// `RGBController_CorsairV2Hardware::SetupZones`.
pub fn keyboard_layout(h: &mut dyn Hid, write_cmd: u8) -> Result<&'static str, ModuleError> {
    Ok(match get_address(h, write_cmd, 0x41)? {
        Some(2) => "ISO",
        Some(4) => "JIS",
        _ => "ANSI",
    })
}

/// True for a PID in the linear keyboard table (software colour path).
pub fn is_keyboard_pid(pid: u16) -> bool {
    LINEAR_KEYBOARDS.iter().any(|k| k.pid == pid) || matrix_layout(pid).is_some()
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
    command(
        h,
        &protocol::set_render_mode(write_cmd, protocol::RENDER_MODE_SW),
    )?;
    command(h, &protocol::lighting_control(write_cmd, ADDR_LIGHTING_HW))?;
    Ok(())
}

/// Send the frame packets the way OpenRGB does: read after the start packet, read
/// after the first block packet, wait 2 ms after each continuation packet, and
/// read after the stop packet. Read timeouts are ignored, as upstream does.
/// The wait uses the host's delay extension; a host without it skips the wait.
fn send_frame(h: &mut dyn Hid, packets: &[Packet]) -> Result<(), ModuleError> {
    let last = packets.len() - 1;
    for (i, p) in packets.iter().enumerate() {
        h.write(p).map_err(proto)?;
        if p[1] == WRITE_K57_ID {
            // No reads; upstream paces only the continuation packets.
            if i > 1 && i < last {
                let _ = h.delay_ms(2);
            }
        } else if i == 0 || i == 1 || i == last {
            let _ = h.read(REPLY_LEN, READ_TIMEOUT_MS);
        } else {
            let _ = h.delay_ms(2);
        }
    }
    Ok(())
}

/// Hardware-mode restore on shutdown (OpenRGB destructor: `SetRenderMode(HW)`).
pub fn restore_hardware_mode(h: &mut dyn Hid, write_cmd: u8) -> Result<(), ModuleError> {
    command(
        h,
        &protocol::set_render_mode(write_cmd, protocol::RENDER_MODE_HW),
    )?;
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
    frame_hardware(h, write_cmd, light_ctrl, colors)
}

/// Hardware-mode frame for a buffer of `colors.len()` slots: colour blocks on
/// endpoint 1, triplets on endpoint 2 (`SetLedsDirectColourBlocks` and
/// `SetLedsDirectTriplets` in `CorsairPeripheralV2HWController`).
fn frame_hardware(
    h: &mut dyn Hid,
    write_cmd: u8,
    light_ctrl: u8,
    colors: &[[u8; 3]],
) -> Result<(), ModuleError> {
    let data = match light_ctrl {
        LIGHT_CTRL1 => protocol::colour_blocks(colors),
        LIGHT_CTRL2 => protocol::triplets(colors),
        _ => return Err(proto("unknown light control endpoint")),
    };
    send_frame(h, &protocol::set_leds(write_cmd, light_ctrl, &data))
}

/// Places one colour per matrix LED at its buffer index (`SetLedsDirect` in
/// the hardware and software controllers). Slots without a key stay black.
pub fn matrix_buffer(
    layout: &MatrixLayout,
    colors: &[[u8; 3]],
) -> Result<Vec<[u8; 3]>, ModuleError> {
    if colors.len() != layout.led_values.len() {
        return Err(proto("colour count does not match the device's LEDs"));
    }
    let mut buffer = vec![[0u8; 3]; layout.buffer_len];
    for (&value, &color) in layout.led_values.iter().zip(colors) {
        buffer[value as usize] = color;
    }
    Ok(buffer)
}

/// Matrix keyboards that OpenRGB drives through its software controller
/// (`DetectCorsairV2SoftwareControllers`): colour blocks on any endpoint.
pub const K57_WIRED_PID: u16 = 0x1B6E;

/// K100 keyboards. The upstream constructor does not probe the light endpoint on
/// them and keeps `LIGHT_CTRL2`.
pub const NO_PROBE_PIDS: &[u16] = &[0x1B7C, 0x1BC5, 0x1B7D];

pub const SOFTWARE_MATRIX_PIDS: &[u16] = &[0x1BA0, 0x1B8D, 0x1BAD, 0x1B6E];

/// Matrix keyboard frame: the whole buffer is sent, so the device receives
/// `buffer_len` colours, not the key count. Hardware-controller keyboards use
/// colour blocks or triplets by endpoint; software-controller keyboards use
/// colour blocks only.
pub fn frame_matrix(
    h: &mut dyn Hid,
    layout: &MatrixLayout,
    write_cmd: u8,
    light_ctrl: u8,
    colors: &[[u8; 3]],
) -> Result<(), ModuleError> {
    let buffer = matrix_buffer(layout, colors)?;
    if SOFTWARE_MATRIX_PIDS.contains(&layout.pid) {
        frame_software(h, layout.buffer_len, write_cmd, light_ctrl, &buffer)
    } else {
        frame_hardware(h, write_cmd, light_ctrl, &buffer)
    }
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
        assert_eq!(open(&mut s).unwrap(), M75_PID);
        assert_eq!(s.writes.len(), 2);
        assert_eq!(&s.writes[0][..4], &[0, 8, 0x02, 0x12]);
        assert_eq!(&s.writes[1][..4], &[0, 8, 0x02, 0x11]);
    }

    #[test]
    fn open_rejects_another_pid() {
        let mut s = Sim {
            writes: vec![],
            replies: vec![reply(Some([0x9F, 0x1B, 0, 0]), 0), reply(None, 0)],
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
            assert_eq!(open(&mut s).unwrap(), m.pid, "{}", m.name);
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

/// Keyboards on the software path whose zones are all linear (no key layout needed).
/// K55 RGB PRO: one linear zone of 1 x 6 LEDs (`k55_rgb_pro_zone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinearKeyboardSpec {
    pub name: &'static str,
    pub pid: u16,
    pub leds: usize,
}

/// A wired device without a key matrix that OpenRGB drives through its software
/// controller. `leds` is the total over the upstream zones, in upstream order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftwareSpec {
    pub name: &'static str,
    pub pid: u16,
    pub leds: usize,
    pub mousemat: bool,
}

const fn soft(name: &'static str, pid: u16, leds: usize, mousemat: bool) -> SoftwareSpec {
    SoftwareSpec {
        name,
        pid,
        leds,
        mousemat,
    }
}

/// Wired mice and mousemats of `DetectCorsairV2SoftwareControllers`. Zone sizes
/// come from `CorsairPeripheralV2Devices.cpp`. Receivers are not listed.
pub const SOFTWARE_DEVICES: &[SoftwareSpec] = &[
    soft("M55 RGB PRO", 0x1B70, 2, false), // middle button + logo
    soft("Harpoon Wireless", 0x1B5E, 2, false), // indicator + logo
    soft("Ironclaw Wireless", 0x1B4C, 6, false), // logo, scroll, buttons, 3 side
    soft("Ironclaw Wireless SE", 0x2B32, 6, false), // as above
    soft("M65 RGB Ultra Wired", 0x1B9E, 3, false), // logo, scroll, indicator
    soft("MM700", 0x1B9B, 3, true),        // left, right, logo
    soft("MM700 3XL", 0x1BC9, 3, true),    // left, right, logo
];

pub fn software_device(pid: u16) -> Option<&'static SoftwareSpec> {
    SOFTWARE_DEVICES.iter().find(|d| d.pid == pid)
}

/// Write command of the K57 RGB Wired. The upstream constructor switches to it,
/// keeps light endpoint 1 and reads no replies to mode and colour writes.
pub const WRITE_K57_ID: u8 = 0x80;

/// The write command upstream uses after the PID request.
pub fn write_cmd_for(pid: u16) -> u8 {
    if pid == K57_WIRED_PID {
        WRITE_K57_ID
    } else {
        WRITE_WIRED_ID
    }
}

/// A write whose reply upstream skips for the K57.
fn command(h: &mut dyn Hid, p: &Packet) -> Result<(), ModuleError> {
    if p[1] == WRITE_K57_ID {
        h.write(p).map_err(proto)?;
    } else {
        exchange(h, p)?;
    }
    Ok(())
}

pub const LINEAR_KEYBOARDS: &[LinearKeyboardSpec] = &[LinearKeyboardSpec {
    name: "K55 RGB PRO",
    pid: 0x1BA4,
    leds: 6,
}];

/// Keepalive period (`CORSAIR_V2_UPDATE_PERIOD`, 30 000 ms). OpenRGB resends the
/// last frame once it is older than this. Here the repeat happens at this age or
/// earlier, never later, so the keyboard does not fall back to its rainbow.
pub const KEEPALIVE_PERIOD_MS: u64 = 30_000;

/// True when the last frame is at least `KEEPALIVE_PERIOD_MS` old.
pub fn keepalive_due(ms_since_last_frame: u64) -> bool {
    ms_since_last_frame >= KEEPALIVE_PERIOD_MS
}

/// `CorsairPeripheralV2SWController::SetLedsDirect`: colour blocks (all reds,
/// greens, blues), regardless of the light endpoint.
pub fn frame_software(
    h: &mut dyn Hid,
    leds: usize,
    write_cmd: u8,
    light_ctrl: u8,
    colors: &[[u8; 3]],
) -> Result<(), ModuleError> {
    if colors.len() != leds {
        return Err(proto("colour count does not match the device's LEDs"));
    }
    send_frame(
        h,
        &protocol::set_leds(write_cmd, light_ctrl, &protocol::colour_blocks(colors)),
    )
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;

    struct Rec(Vec<Vec<u8>>);
    impl Hid for Rec {
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.0.push(r.to_vec());
            Ok(r.len())
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            Err(proto("no reply"))
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }

    #[test]
    fn k55_is_six_linear_leds() {
        let k = LINEAR_KEYBOARDS[0];
        assert_eq!((k.pid, k.leds), (0x1BA4, 6));
    }

    #[test]
    fn k55_frame_is_colour_blocks_inside_a_transaction() {
        let mut h = Rec(vec![]);
        let colors = [
            [1, 2, 3],
            [4, 5, 6],
            [7, 8, 9],
            [10, 11, 12],
            [13, 14, 15],
            [16, 17, 18],
        ];
        frame_software(&mut h, 6, 8, LIGHT_CTRL2, &colors).unwrap();
        // start, block header with length 18, one data packet, stop
        assert_eq!(h.0.len(), 3);
        assert_eq!(&h.0[1][4..6], &[18, 0]);
        assert_eq!(
            &h.0[1][8..26],
            &[1, 4, 7, 10, 13, 16, 2, 5, 8, 11, 14, 17, 3, 6, 9, 12, 15, 18]
        );
    }

    #[test]
    fn keepalive_only_after_thirty_seconds() {
        assert!(!keepalive_due(29_999));
        assert!(keepalive_due(30_000));
    }

    #[test]
    fn frame_rejects_wrong_count() {
        let mut h = Rec(vec![]);
        assert!(frame_software(&mut h, 6, 8, LIGHT_CTRL2, &[[0, 0, 0]]).is_err());
        assert!(h.0.is_empty());
    }
}

#[cfg(test)]
mod pacing_tests {
    use super::*;

    /// Counts writes, reads and delays, in call order.
    #[derive(Default)]
    struct Log {
        events: Vec<&'static str>,
        writes: Vec<Vec<u8>>,
    }
    impl Hid for Log {
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.events.push("w");
            self.writes.push(r.to_vec());
            Ok(r.len())
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            self.events.push("r");
            Err(proto("timeout"))
        }
        fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
            assert_eq!(ms, 2);
            self.events.push("d");
            Ok(())
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }

    #[test]
    fn single_block_frame_reads_after_start_block_and_stop() {
        let mut h = Log::default();
        let spec = MICE.iter().find(|m| m.pid == 0x1BF0).unwrap();
        frame(
            &mut h,
            spec,
            protocol::WRITE_WIRED_ID,
            LIGHT_CTRL2,
            &[[1, 2, 3], [4, 5, 6]],
        )
        .unwrap();
        assert_eq!(h.events, vec!["w", "r", "w", "r", "w", "r"]);
    }

    #[test]
    fn continuation_packets_are_paced_by_two_milliseconds() {
        let mut h = Log::default();
        // 18 bytes for the K55 plus a 70-byte payload: start, block 1, one continuation, stop.
        let colors = vec![[0u8, 0, 0]; 30]; // 90 bytes of colour blocks, so continuations
        frame_software(&mut h, 30, protocol::WRITE_WIRED_ID, LIGHT_CTRL1, &colors).unwrap();
        // Start: write, read. Block 1: write, read. Continuation: write, delay. Stop: write, read.
        assert_eq!(h.events, vec!["w", "r", "w", "r", "w", "d", "w", "r"]);
    }

    #[test]
    fn shutdown_restores_hardware_mode_on_the_wire() {
        let mut h = Log::default();
        restore_hardware_mode(&mut h, protocol::WRITE_WIRED_ID).unwrap();
        assert_eq!(&h.writes[0][..6], &[0, 8, 0x01, 0x03, 0, 0x01]);
    }
}

#[cfg(test)]
mod matrix_tests {
    use super::*;

    fn k70_ansi() -> &'static MatrixLayout {
        matrix_layout(0x1B73).expect("K70 TKL ANSI layout")
    }

    #[test]
    fn k70_ansi_has_97_leds_and_is_a_keyboard() {
        assert_eq!(k70_ansi().led_values.len(), 97);
        assert_eq!(leds_for_pid(0x1B73), Some(97));
        assert!(is_keyboard_pid(0x1B73));
    }

    #[test]
    fn colours_land_on_their_key_slots_and_the_rest_stay_black() {
        let layout = k70_ansi();
        let colors: Vec<[u8; 3]> = (0..97).map(|i| [i as u8 + 1, 0, 0]).collect();
        let buffer = matrix_buffer(layout, &colors).unwrap();
        assert_eq!(buffer.len(), layout.buffer_len);
        for (i, &value) in layout.led_values.iter().enumerate() {
            assert_eq!(buffer[value as usize], colors[i]);
        }
        let used: std::collections::BTreeSet<u16> = layout.led_values.iter().copied().collect();
        for (slot, px) in buffer.iter().enumerate() {
            if !used.contains(&(slot as u16)) {
                assert_eq!(*px, [0, 0, 0], "slot {slot}");
            }
        }
    }

    #[test]
    fn matrix_frame_rejects_wrong_colour_count() {
        let layout = k70_ansi();
        assert!(matrix_buffer(layout, &[[0, 0, 0]; 5]).is_err());
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// Answers every write with one GET reply carrying `value` in bytes 3..=6.
    /// `error` sets reply byte 2 (protocol error).
    struct Answer {
        value: u32,
        error: bool,
    }

    impl Hid for Answer {
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            Ok(r.len())
        }
        fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            let mut r = vec![0u8; len];
            r[2] = u8::from(self.error);
            r[3..7].copy_from_slice(&self.value.to_le_bytes());
            Ok(r)
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }

    fn layout_of(value: u32, error: bool) -> &'static str {
        keyboard_layout(&mut Answer { value, error }, WRITE_WIRED_ID).unwrap()
    }

    #[test]
    fn layout_codes_map_like_openrgb() {
        assert_eq!(layout_of(1, false), "ANSI");
        assert_eq!(layout_of(2, false), "ISO");
        assert_eq!(layout_of(3, false), "ANSI"); // ABNT is treated as ANSI
        assert_eq!(layout_of(4, false), "JIS");
        assert_eq!(layout_of(9, false), "ANSI"); // unknown
        assert_eq!(layout_of(2, true), "ANSI"); // protocol error
    }

    #[test]
    fn iso_and_jis_have_their_own_led_counts_and_buffers() {
        let iso = matrix_layout_named(0x1B73, "ISO").unwrap();
        let jis = matrix_layout_named(0x1B73, "JIS").unwrap();
        assert_eq!(iso.led_values.len(), 98);
        assert_eq!(jis.led_values.len(), 99);
        let colors = vec![[5u8, 5, 5]; 98];
        let buffer = matrix_buffer(iso, &colors).unwrap();
        assert_eq!(buffer.len(), iso.buffer_len);
        // An ANSI-sized frame must not be accepted for an ISO keyboard.
        assert!(matrix_buffer(iso, &[[0, 0, 0]; 97]).is_err());
    }
}
