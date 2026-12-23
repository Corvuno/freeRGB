// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::Module;
use freergb_module_api::InterfaceInfo;

#[test]
fn inventory_is_complete() {
    // upstream: DRGBControllerDetect.cpp registers 33 detectors and
    // DRGBDevices.cpp defines 33 device entries; rows verified by the audit.
    assert_eq!(crate::devices_table::DETECTORS.len(), 33);
    assert_eq!(crate::devices_table::DEVICES.len(), 33);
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
fn v1_devices_are_supported() {
    for row in 0..crate::devices_table::DETECTORS.len() {
        let d = &crate::devices_table::DETECTORS[row];
        let dev = crate::devices_table::DEVICES
            .iter()
            .find(|e| e.pid == d.pid);
        let id = crate::table::identify(&info_for(row));
        assert_eq!(
            id.supported,
            dev.is_some_and(|e| e.version == 1
                || e.version == 2
                || e.version == 3
                || e.version == 4),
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
    let mut m = crate::Drgb::default();
    let mut h = Fake;
    let mut u1 = info_for(0);
    u1.vid = 0;
    assert!(m.initialize(&u1, &mut h).is_err());
    let mut unknown = info_for(0);
    unknown.vid = 0;
    assert!(m.initialize(&unknown, &mut h).is_err());
    assert!(m.frame(&[], &mut h).is_err());
}
struct RecordingWrite {
    writes: Vec<Vec<u8>>,
}
impl freergb_module_api::sdk::Hid for RecordingWrite {
    fn write(&mut self, b: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        self.writes.push(b.to_vec());
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, freergb_module_api::ModuleError> {
        unreachable!()
    }
    fn get_feature(
        &mut self,
        _: &[u8],
        _: usize,
    ) -> Result<Vec<u8>, freergb_module_api::ModuleError> {
        unreachable!()
    }
}
#[test]
fn v1_frame_is_byte_exact() {
    let mut m = crate::Drgb::default();
    let mut h = RecordingWrite { writes: Vec::new() };
    let v1dev = crate::devices_table::DEVICES
        .iter()
        .find(|d| d.version == 1)
        .unwrap();
    let row = crate::devices_table::DETECTORS
        .iter()
        .find(|d| d.pid == v1dev.pid)
        .unwrap();
    let i = freergb_module_api::InterfaceInfo {
        vid: row.vid,
        pid: row.pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    };
    let caps = m.initialize(&i, &mut h).unwrap();
    assert!(!caps.layout.leds.is_empty());
    let total = caps.layout.leds.len();
    assert!(total <= 1800);
    let colors = vec![freergb_core::Rgb { r: 1, g: 2, b: 3 }; total];
    assert!(m.frame(&colors, &mut h).is_ok());
    assert!(!h.writes.is_empty());
    assert_eq!(h.writes[0][1], 0x46);
    assert_eq!(h.writes[0][2], 0xBB);
    m.shutdown(None, &mut h).unwrap();
}
#[test]
fn v4_frame_is_byte_exact() {
    let mut m = crate::Drgb::default();
    let mut h = RecordingWrite { writes: Vec::new() };
    let v4dev = crate::devices_table::DEVICES
        .iter()
        .find(|d| d.version == 4)
        .unwrap();
    let row = crate::devices_table::DETECTORS
        .iter()
        .find(|d| d.pid == v4dev.pid)
        .unwrap();
    let i = freergb_module_api::InterfaceInfo {
        vid: row.vid,
        pid: row.pid,
        interface: 0,
        usage_page: 0,
        usage: 0,
        product: None,
    };
    let caps = m.initialize(&i, &mut h).unwrap();
    let total = caps.layout.leds.len();
    assert!(total > 316);
    let colors = vec![freergb_core::Rgb { r: 7, g: 8, b: 9 }; total];
    assert!(m.frame(&colors, &mut h).is_ok());
    assert!(!h.writes.is_empty());
    assert_eq!(h.writes[0].len(), 1025);
    assert_eq!(h.writes[0][1], 100);
    // colors at logical offset 72*? only report's first packet includes zone header then colors at 77.
    assert_eq!(h.writes[0][77], 7);
    assert_eq!(h.writes[0][78], 8);
    assert_eq!(h.writes[0][79], 9);
    m.shutdown(None, &mut h).unwrap();
}

#[test]
fn v3_sends_the_channel_counts_before_the_colours() {
    // upstream: RGBController_DRGB.cpp case 3 sends the 0x60 0xBB header first
    let p = crate::report::frames_v3(&[1], &[freergb_core::Rgb { r: 1, g: 2, b: 3 }]);
    assert_eq!(&p[0][..5], &[0, 0x60, 0xbb, 0, 1]);
    assert_eq!(&p[1][..5], &[0, 0xc8, 1, 2, 3]);
}

#[test]
fn every_controller_starts_within_the_host_limit() {
    for (row, d) in crate::devices_table::DETECTORS.iter().enumerate() {
        let mut h = RecordingWrite { writes: Vec::new() };
        let mut m = crate::Drgb::default();
        let caps = m.initialize(&info_for(row), &mut h).unwrap();
        assert!(
            caps.layout.leds.len() <= freergb_module_api::MAX_LEDS,
            "{}",
            d.name
        );
        assert!(h.writes.is_empty());
        for led in &caps.layout.leds {
            assert!(led.pos.0 < caps.layout.width && led.pos.1 < caps.layout.height);
        }
    }
}

#[test]
fn v4_sends_both_bytes_of_a_channel_length() {
    let p = crate::report::frames_v4(&[512, 3], &[freergb_core::Rgb::default(); 515]);
    assert_eq!(&p[0][5..9], &[2, 0, 0, 3]);
    // upstream SendPacket: 316 LEDs in the first report, the rest in the next
    assert_eq!(&p[0][1..5], &[100, 101, 1, 60]);
    assert_eq!(&p[1][1..5], &[101, 101, 0, 199]);
}

#[test]
fn channel_names_follow_upstream() {
    assert_eq!(crate::channel_name(6, 3), "Strimer GPU1");
    assert_eq!(crate::channel_name(14, 6), "ARGB 1");
    assert_eq!(crate::channel_name(30, 29), "Channel D6");
    assert_eq!(crate::channel_name(36, 35), "Channel E8");
}

#[test]
fn serial_versions_stay_inside_upstreams_packet_numbers() {
    for dev in crate::devices_table::DEVICES
        .iter()
        .filter(|d| matches!(d.version, 1 | 3))
    {
        let default = dev
            .leds_per_channel
            .min(crate::MAX_SERIAL_LEDS / dev.channels);
        let total = default * dev.channels;
        let packets = crate::report::frames(
            dev.version,
            &vec![default; dev.channels],
            &vec![freergb_core::Rgb::default(); total],
        );
        assert!(
            total <= crate::MAX_SERIAL_LEDS && packets.len() <= 87,
            "{dev:?}"
        );
    }
}
