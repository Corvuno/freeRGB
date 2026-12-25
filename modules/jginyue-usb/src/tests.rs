// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

#[derive(Default)]
struct Fake {
    written: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
    answer: Vec<u8>,
}

impl Hid for Fake {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.written.push(p.to_vec());
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.answer.clone())
    }
    fn send_feature(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(p.to_vec());
        Ok(p.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("this module reads input reports only")
    }
}

const IFACE: InterfaceInfo = InterfaceInfo {
    vid: VID,
    pid: PID,
    interface: 0,
    usage_page: 0,
    usage: 0,
    product: None,
};

#[test]
fn headers_are_set_up_once_and_colours_are_byte_exact() {
    let mut m = Device::default();
    let mut h = Fake {
        answer: vec![1, 0x5A, 2, 7],
        ..Fake::default()
    };
    let c = m.initialize(&IFACE, &mut h).unwrap();
    assert_eq!(c.firmware.as_deref(), Some("2.7"));
    assert_eq!(c.layout.leds.len(), 200);
    assert_eq!(h.written[0][..3], [1, 0xA0, 0]);
    h.written.clear();

    let mut colors = vec![Rgb { r: 1, g: 2, b: 3 }; 200];
    m.frame(&colors, &mut h).unwrap();
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(
        h.written,
        [setup_report(1).to_vec(), setup_report(2).to_vec()]
    );
    assert_eq!(h.written[0][..7], [5, 1, 100, 1, 0, 1, 0]);
    assert_eq!(h.features.len(), 2);
    assert_eq!(h.features[0].len(), 302);
    assert_eq!(h.features[0][..5], [4, 1, 1, 2, 3]);
    assert_eq!(h.features[0][299..], [1, 2, 3]);

    colors[100] = Rgb { r: 9, g: 8, b: 7 };
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.written.len(), 2);
    assert_eq!(h.features.len(), 3);
    assert_eq!(h.features[2][..5], [4, 2, 9, 8, 7]);
}

#[test]
fn nothing_but_the_query_is_sent_without_an_answer() {
    let mut m = Device::default();
    let mut h = Fake::default();
    assert!(m.initialize(&IFACE, &mut h).is_err());
    assert!(m.frame(&[Rgb { r: 0, g: 0, b: 0 }; 200], &mut h).is_err());
    assert_eq!(h.written.len(), 1);
    assert!(h.features.is_empty());
}
