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
        && crate::session::MICE.iter().any(|m| m.pid == d.pid))
        || (d.handler == "DetectCorsairV2SoftwareControllers"
            && crate::session::is_keyboard_pid(d.pid))
}

#[test]
fn only_the_eight_simulated_mice_are_claimed() {
    let mut claimed = 0;
    for row in 0..crate::devices_table::DETECTORS.len() {
        let id = crate::table::identify(&info_for(row));
        assert_eq!(id.supported, is_claimed_mouse(row), "row {}", row);
        if id.supported {
            claimed += 1;
            let want = if crate::session::is_keyboard_pid(crate::devices_table::DETECTORS[row].pid)
            {
                freergb_module_api::DeviceKind::Keyboard
            } else {
                freergb_module_api::DeviceKind::Mouse
            };
            assert_eq!(id.kind, Some(want));
            assert!(id.reason.is_none());
        } else {
            assert!(id.reason.is_some());
        }
    }
    assert_eq!(
        claimed,
        crate::session::MICE.len() + crate::session::LINEAR_KEYBOARDS.len()
    );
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
            is_keyboard: true,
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
