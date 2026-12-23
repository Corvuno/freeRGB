// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::Module;
use freergb_module_api::InterfaceInfo;

#[test]
fn inventory_is_complete() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 39);
    // upstream: CorsairPeripheralControllerDetect.cpp row PIDs are unique except
    // intentionally duplicated usage rows; every row routes to one of three handlers.
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.vid == 0x1b1c));
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.handler.starts_with("DetectCorsair")));
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &crate::devices_table::DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    }
}

#[test]
fn mouse_class_devices_are_supported() {
    for row in 0..crate::devices_table::DETECTORS.len() {
        let d = &crate::devices_table::DETECTORS[row];
        let id = crate::table::identify(&info_for(row));
        assert_eq!(
            id.supported,
            crate::table::supported_pid(d.pid),
            "row {}",
            row
        );
    }
}

#[test]
fn unsupported_initialize_fails_without_io() {
    use freergb_module_api::sdk::Hid;
    use freergb_module_api::ModuleError;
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
    let mut m = crate::CorsairPeripheral::default();
    let mut h = Fake;
    // a recognized detector row: still unsupported, still no I/O
    assert!(m.initialize(&info_for(0), &mut h).is_err());
    // unknown VID/PID
    let mut i = info_for(0);
    i.vid = 0x1234;
    assert!(m.initialize(&i, &mut h).is_err());
    // frame is refused when not initialized
    assert!(m.frame(&[], &mut h).is_err());
}

#[test]
fn wrong_interface_or_usage_is_not_supported() {
    let mut i = info_for(0);
    i.interface = 7;
    // Detector rows are matched by VID/PID only in the upstream table; the module
    // reports them as inventoried-unsupported on every interface, never supported.
    assert!(!crate::table::identify(&i).supported);
}
struct FirmwareMouse {
    writes: Vec<Vec<u8>>,
}
impl freergb_module_api::sdk::Hid for FirmwareMouse {
    fn write(&mut self, b: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        let mut v = vec![0u8; 65];
        v[0x14] = 0xC1;
        Ok(v)
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(
        &mut self,
        _: &[u8],
        _: usize,
    ) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        let mut v = vec![0u8; 65];
        v[0x14] = 0xC1;
        Ok(v)
    }
}
#[test]
fn mouse_full_sequence_is_byte_exact() {
    let mut m = crate::CorsairPeripheral::default();
    let mut h = FirmwareMouse { writes: Vec::new() };
    let d = crate::devices_table::DETECTORS
        .iter()
        .find(|d| d.pid == 0x1b34)
        .unwrap();
    let i = freergb_module_api::InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    };
    let caps = m.initialize(&i, &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 15);
    // Query, special function control, then lighting control.
    assert_eq!(h.writes.len(), 3);
    assert_eq!(&h.writes[1][..4], &[0, 0x07, 0x04, 0x02]);
    assert_eq!(&h.writes[2][1..3], &[0x07, 0x05]);
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(&h.writes[3][..4], &[0, 0x07, 0x04, 0x01]);
}

struct Keyboard(Vec<Vec<u8>>);
impl freergb_module_api::sdk::Hid for Keyboard {
    fn write(&mut self, b: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        self.0.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        let mut v = vec![0u8; 65];
        v[0x14] = 0xC0;
        Ok(v)
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        panic!("not used when the read answers")
    }
    fn get_feature(
        &mut self,
        _: &[u8],
        _: usize,
    ) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        panic!("not used when the read answers")
    }
}

fn keyboard_info(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x1b1c,
        pid,
        interface: 1,
        usage_page: 0xffc2,
        usage: 0,
        product: None,
    }
}

#[test]
fn keyboards_only_get_query_lighting_control_and_colours() {
    for (pid, leds, tail) in [(0x1b13, 113, 24), (0x1b33, 116, 24), (0x1b11, 135, 48)] {
        let mut m = crate::CorsairPeripheral::default();
        let mut h = Keyboard(Vec::new());
        let caps = m.initialize(&keyboard_info(pid), &mut h).unwrap();
        assert_eq!(caps.layout.leds.len(), leds);
        assert_eq!(h.0.len(), 2);
        assert_eq!(&h.0[1][1..6], &[0x07, 0x05, 0x02, 0x00, 0x03]);
        let c = freergb_core::Rgb { r: 1, g: 2, b: 3 };
        m.frame(&vec![c; leds], &mut h).unwrap();
        let sent = &h.0[2..];
        assert_eq!(sent.len(), 12);
        assert_eq!(sent[2][3], tail);
        assert_eq!(&sent[3][1..6], &[0x07, 0x28, 1, 3, 1]);
        assert_eq!(&sent[11][1..6], &[0x07, 0x28, 3, 3, 2]);
        assert_eq!((sent[0][5], sent[4][5], sent[8][5]), (1, 2, 3));
    }
}

#[test]
fn keyboards_that_need_key_mapping_writes_are_refused() {
    for pid in [
        0x1b3d, 0x1b4f, 0x1b2d, 0x1b82, 0x1b38, 0x1b49, 0x1b6b, 0x1b55, 0x1b48,
    ] {
        assert!(!crate::table::identify(&keyboard_info(pid)).supported);
    }
}

#[test]
fn every_ported_keyboard_reaches_the_catalog() {
    use crate::{devices_table::DETECTORS, table};
    let missing: Vec<_> = DETECTORS
        .iter()
        .filter(|d| table::keyboard_layout(d.pid).is_some())
        .filter(|d| !table::identify(&table::catalog_interface(d)).supported)
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}
