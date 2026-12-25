// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[test]
fn inventory_is_complete() {
    // upstream: 38 detector rows; the K70 CORE rows (1b1c:1bfd/1bff policy) are
    // not inventoried -> 36 rows; every row routes to Software/Hardware handlers.
    assert_eq!(crate::devices_table::DETECTORS.len(), 36);
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.vid == 0x1b1c));
    // policy devices must never appear
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.pid != 0x1bfd && d.pid != 0x1bff));
    // the K70 RGB TKL rows exist both as hardware/software handlers
    assert!(crate::devices_table::DETECTORS
        .iter()
        .any(|d| d.handler == "DetectCorsairV2HardwareControllers"));
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &crate::devices_table::DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface as i32,
        usage_page: d.usage_page,
        usage: 0,
        product: None,
    }
}

fn is_claimed_mouse(row: usize) -> bool {
    let d = &crate::devices_table::DETECTORS[row];
    (d.handler == "DetectCorsairV2HardwareControllers"
        && (crate::session::MICE.iter().any(|m| m.pid == d.pid)
            || crate::session::matrix_layout(d.pid).is_some()))
        || (d.handler == "DetectCorsairV2SoftwareControllers"
            && (crate::session::is_keyboard_pid(d.pid)
                || crate::session::software_device(d.pid).is_some()))
}

#[test]
fn only_the_tabled_devices_are_claimed() {
    let mut claimed = 0;
    for row in 0..crate::devices_table::DETECTORS.len() {
        let id = crate::table::identify(&info_for(row));
        assert_eq!(id.supported, is_claimed_mouse(row), "row {}", row);
        if id.supported {
            claimed += 1;
            let want = if crate::session::is_keyboard_pid(crate::devices_table::DETECTORS[row].pid)
            {
                freergb_module_api::DeviceKind::Keyboard
            } else if crate::session::software_device(crate::devices_table::DETECTORS[row].pid)
                .is_some_and(|d| d.mousemat)
            {
                freergb_module_api::DeviceKind::Mousemat
            } else {
                freergb_module_api::DeviceKind::Mouse
            };
            assert_eq!(id.kind, Some(want));
            assert!(id.reason.is_none());
        } else {
            assert!(id.reason.is_some());
        }
    }
    let expected = crate::session::MICE.len()
        + crate::session::LINEAR_KEYBOARDS.len()
        + crate::session::SOFTWARE_DEVICES.len()
        + crate::devices_table::DETECTORS
            .iter()
            .filter(|d| crate::session::matrix_layout(d.pid).is_some())
            .count();
    assert_eq!(claimed, expected);
}

#[test]
fn every_k70_pid_has_a_claimed_hardware_detector_row() {
    // 0x2B01 has key tables but no detector row in OpenRGB's device table,
    // so nothing can claim it yet.
    for pid in [
        0x1B73u16, 0x1BC4, 0x1BB3, 0x1BB9, 0x1B89, 0x1B7C, 0x1BC5, 0x1B7D, 0x1BC7, 0x1BED,
    ] {
        let rows = (0..crate::devices_table::DETECTORS.len())
            .filter(|r| crate::devices_table::DETECTORS[*r].pid == pid)
            .collect::<Vec<_>>();
        assert!(!rows.is_empty(), "{pid:04X} has no detector row");
        for r in rows {
            assert!(
                crate::table::identify(&info_for(r)).supported,
                "{pid:04X} row {r}"
            );
        }
    }
}

#[test]
fn every_mouse_in_the_table_has_a_detector_row() {
    for m in crate::session::MICE {
        assert!(
            crate::devices_table::DETECTORS
                .iter()
                .any(|d| d.pid == m.pid && d.handler == "DetectCorsairV2HardwareControllers"),
            "{} (PID {:04X}) has no hardware detector row",
            m.name,
            m.pid
        );
    }
}

#[test]
fn wrong_interface_or_usage_page_is_not_supported() {
    let mut i = info_for(0);
    i.interface = 0; // upstream registers interface 1 with page 0xFF42
    assert!(!crate::table::identify(&i).supported);
    let mut i2 = info_for(0);
    i2.usage_page = 0x0001;
    assert!(!crate::table::identify(&i2).supported);
}

#[test]
fn unsupported_initialize_fails_without_io() {
    struct Fake;
    impl Hid for Fake {
        fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("no device I/O may happen for unsupported devices")
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            panic!("no device I/O may happen for unsupported devices")
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("no device I/O may happen for unsupported devices")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("no device I/O may happen for unsupported devices")
        }
    }
    let mut m = crate::CorsairPeripheralV2::default();
    let mut h = Fake;
    let unclaimed = (0..crate::devices_table::DETECTORS.len())
        .find(|r| !is_claimed_mouse(*r))
        .unwrap();
    assert!(m.initialize(&info_for(unclaimed), &mut h).is_err());
    assert!(m.frame(&[], &mut h).is_err());
}

#[test]
fn keepalive_resends_the_last_keyboard_frame_at_thirty_seconds() {
    use freergb_core::Rgb;
    use std::cell::RefCell;
    struct Rec(RefCell<Vec<Vec<u8>>>);
    impl Hid for Rec {
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.0.borrow_mut().push(r.to_vec());
            Ok(r.len())
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            Err(ModuleError::new(
                freergb_module_api::ErrorCode::Protocol,
                "no reply",
            ))
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }
    use freergb_module_api::sdk::Module;
    // An active keyboard without I/O: the state initialize() stores.
    let mut m = crate::CorsairPeripheralV2 {
        active: Some(crate::Active {
            pid: 0x1BA4,
            leds: 6,
            software: true,
            layout: "ANSI",
            write_cmd: 8,
            light_ctrl: 34,
            last_frame: None,
            ticks_since_frame: 0,
        }),
    };
    assert_eq!(m.tick_interval_ms(), Some(crate::TICK_MS));
    let mut h = Rec(RefCell::new(vec![]));
    let colors = [Rgb { r: 1, g: 2, b: 3 }; 6];
    m.frame(&colors, &mut h).unwrap();
    let after_frame = h.0.borrow().len();
    // Ticks at 5 s, 10 s, ... 25 s do nothing; the sixth (30 s) resends.
    for _ in 0..5 {
        m.tick(&mut h).unwrap();
    }
    assert_eq!(h.0.borrow().len(), after_frame);
    m.tick(&mut h).unwrap();
    assert_eq!(h.0.borrow().len(), after_frame + 3); // start, block, stop
}

#[test]
fn k70_keepalive_resends_the_same_mapped_frame_as_the_first_frame() {
    use freergb_core::Rgb;
    use freergb_module_api::sdk::Module;
    use std::cell::RefCell;
    struct Rec(RefCell<Vec<Vec<u8>>>);
    impl Hid for Rec {
        fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
            self.0.borrow_mut().push(r.to_vec());
            Ok(r.len())
        }
        fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
            Err(ModuleError::new(
                freergb_module_api::ErrorCode::Protocol,
                "no reply",
            ))
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
            panic!("unused")
        }
        fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
            panic!("unused")
        }
    }
    // K70 TKL on the hardware endpoint 2 (triplets), 97 key colours.
    let mut m = crate::CorsairPeripheralV2 {
        active: Some(crate::Active {
            pid: 0x1B73,
            leds: 97,
            software: true,
            layout: "ANSI",
            write_cmd: 8,
            light_ctrl: 34,
            last_frame: None,
            ticks_since_frame: 0,
        }),
    };
    let colors = vec![Rgb { r: 9, g: 8, b: 7 }; 97];
    let mut h = Rec(RefCell::new(vec![]));
    m.frame(&colors, &mut h).unwrap();
    let first: Vec<Vec<u8>> = h.0.borrow().clone();
    for _ in 0..6 {
        m.tick(&mut h).unwrap();
    }
    let all = h.0.borrow().clone();
    assert_eq!(all.len(), first.len() * 2);
    assert_eq!(
        &all[first.len()..],
        &first[..],
        "keepalive must match the mapped frame"
    );
}

#[test]
fn software_matrix_keyboards_are_claimed_on_their_software_handler() {
    for pid in crate::session::SOFTWARE_MATRIX_PIDS {
        let rows: Vec<usize> = (0..crate::devices_table::DETECTORS.len())
            .filter(|r| crate::devices_table::DETECTORS[*r].pid == *pid)
            .collect();
        assert!(!rows.is_empty(), "{pid:04X} has no detector row");
        for r in rows {
            let d = &crate::devices_table::DETECTORS[r];
            assert_eq!(d.handler, "DetectCorsairV2SoftwareControllers", "{pid:04X}");
            let id = crate::table::identify(&info_for(r));
            assert!(id.supported, "{pid:04X} row {r}");
            assert_eq!(id.kind, Some(freergb_module_api::DeviceKind::Keyboard));
        }
    }
}

/// Simulated device: records writes, answers every read with the next reply.
struct Device {
    pid: u16,
    writes: Vec<Vec<u8>>,
    reads: usize,
}

impl Hid for Device {
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(r.to_vec());
        Ok(r.len())
    }
    fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        self.reads += 1;
        let mut reply = vec![0u8; len];
        // Answer to the PID request (address 0x12).
        if self
            .writes
            .last()
            .is_some_and(|w| w[2] == 2 && w[3] == 0x12)
        {
            reply[3..5].copy_from_slice(&self.pid.to_le_bytes());
        }
        Ok(reply)
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("unused")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("unused")
    }
}

fn info_for_pid(pid: u16) -> InterfaceInfo {
    let row = crate::devices_table::DETECTORS
        .iter()
        .position(|d| d.pid == pid)
        .unwrap();
    info_for(row)
}

#[test]
fn software_mousemat_sends_colour_blocks_and_keeps_alive() {
    use freergb_core::Rgb;
    let mut h = Device {
        pid: 0x1B9B,
        writes: vec![],
        reads: 0,
    };
    let mut m = crate::CorsairPeripheralV2::default();
    let caps = m.initialize(&info_for_pid(0x1B9B), &mut h).unwrap();
    assert_eq!(caps.kind, freergb_module_api::DeviceKind::Mousemat);
    assert_eq!(caps.layout.leds.len(), 3);
    assert_eq!(m.tick_interval_ms(), Some(crate::TICK_MS));
    h.writes.clear();
    let c = |r, g, b| Rgb { r, g, b };
    m.frame(&[c(1, 2, 3), c(4, 5, 6), c(7, 8, 9)], &mut h)
        .unwrap();
    assert_eq!(h.writes.len(), 3);
    // Length 9, then all reds, all greens, all blues.
    assert_eq!(&h.writes[1][4..6], &[9, 0]);
    assert_eq!(&h.writes[1][8..17], &[1, 4, 7, 2, 5, 8, 3, 6, 9]);
}

#[test]
fn k57_uses_write_command_0x80_and_reads_no_replies_to_writes() {
    use freergb_core::Rgb;
    let mut h = Device {
        pid: 0x1B6E,
        writes: vec![],
        reads: 0,
    };
    let mut m = crate::CorsairPeripheralV2::default();
    let caps = m.initialize(&info_for_pid(0x1B6E), &mut h).unwrap();
    // PID on 0x08, then 0x11, software mode, lighting control and layout on 0x80.
    let ids: Vec<u8> = h.writes.iter().map(|w| w[1]).collect();
    assert_eq!(ids, [0x08, 0x80, 0x80, 0x80, 0x80]);
    // Replies are read for the two address requests after the switch and the PID.
    assert_eq!(h.reads, 3);
    let order: Vec<(u8, u8)> = h.writes.iter().map(|w| (w[2], w[3])).collect();
    assert_eq!(order, [(2, 0x12), (2, 0x11), (2, 0x41), (1, 3), (2, 0x5F)]);
    h.writes.clear();
    h.reads = 0;
    let colors = vec![Rgb { r: 1, g: 2, b: 3 }; caps.layout.leds.len()];
    m.frame(&colors, &mut h).unwrap();
    assert!(h.writes.iter().all(|w| w[1] == 0x80));
    // Start transaction on light endpoint 1.
    assert_eq!(&h.writes[0][2..5], &[0x0D, 0, 1]);
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.reads, 0);
}
