// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

struct RecordingFeature {
    features: Vec<Vec<u8>>,
}
impl Hid for RecordingFeature {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        unreachable!()
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        unreachable!()
    }
}

#[test]
fn frame_is_byte_exact() {
    let mut m = crate::RoccatBurstCore::default();
    let mut h = RecordingFeature {
        features: Vec::new(),
    };
    let i = InterfaceInfo {
        vid: 0x1E7D,
        pid: 0x2DE6,
        interface: 3,
        usage_page: 0xFF01,
        usage: 0x0001,
        product: None,
    };
    let _ = m.initialize(&i, &mut h).unwrap();
    assert_eq!(h.features.len(), 1);
    assert_eq!(h.features[0], vec![0x0E, 0x06, 0x01, 0x01, 0x00, 0xFF]);
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }], &mut h).unwrap();
    assert_eq!(h.features.len(), 2);
    let p = &h.features[1];
    assert_eq!(p.len(), 11);
    assert_eq!(&p[0..6], &[0x0D, 0x0B, 1, 2, 3, 0]);
    m.shutdown(None, &mut h).unwrap();
}

#[test]
fn burst_pro_two_led_frame_is_byte_exact() {
    // Expected bytes follow upstream SendDirect: 0x0D, 0x0B, then RGB per LED.
    let mut m = crate::RoccatBurstCore::default();
    let mut h = RecordingFeature {
        features: Vec::new(),
    };
    let i = InterfaceInfo {
        vid: 0x1E7D,
        pid: 0x2DE1,
        interface: 3,
        usage_page: 0xFF01,
        usage: 0x0001,
        product: None,
    };
    let caps = m.initialize(&i, &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), 2);
    assert_eq!(h.features[0], vec![0x0E, 0x06, 0x01, 0x01, 0x00, 0xFF]);
    m.frame(
        &[Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 4, g: 5, b: 6 }],
        &mut h,
    )
    .unwrap();
    assert_eq!(h.features[1], vec![0x0D, 0x0B, 1, 2, 3, 4, 5, 6, 0, 0, 0]);
    // One colour is not a valid frame for a two-LED device.
    assert!(m.frame(&[Rgb { r: 1, g: 2, b: 3 }], &mut h).is_err());
}

#[test]
fn burst_pro_is_identified_with_two_leds_and_core_with_one() {
    let pro = InterfaceInfo {
        vid: 0x1E7D,
        pid: 0x2DE1,
        interface: 3,
        usage_page: 0xFF01,
        usage: 0x0001,
        product: None,
    };
    let id = crate::table::identify(&pro);
    assert!(id.supported);
    assert_eq!(id.model.as_deref(), Some("Roccat Burst Pro"));
    assert_eq!(crate::table::model(&pro).map(|m| m.1), Some(2));
    let mut core = pro.clone();
    core.pid = 0x2DE6;
    assert_eq!(crate::table::model(&core).map(|m| m.1), Some(1));
    let mut wrong_iface = pro;
    wrong_iface.interface = 0;
    assert!(!crate::table::identify(&wrong_iface).supported);
}
