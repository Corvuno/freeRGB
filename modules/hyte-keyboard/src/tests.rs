// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

#[derive(Default)]
struct Fake {
    written: Vec<Vec<u8>>,
    features: Vec<Vec<u8>>,
    delays: Vec<u64>,
}
impl Hid for Fake {
    fn delay_ms(&mut self, ms: u64) -> Result<(), ModuleError> {
        self.delays.push(ms);
        Ok(())
    }
    fn write(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.written.push(p.to_vec());
        Ok(p.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("this module never reads")
    }
    fn send_feature(&mut self, p: &[u8]) -> Result<usize, ModuleError> {
        self.features.push(p.to_vec());
        Ok(p.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("this module never reads")
    }
}

fn iface(vid: u16, pid: u16, usage_page: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid,
        pid,
        interface: 0,
        usage_page,
        usage: 0,
        product: None,
    }
}

#[test]
fn a_frame_is_two_streams_of_six_and_three_pages() {
    let mut m = Device::default();
    let mut h = Fake::default();
    let mut i = iface(VID, PID, USAGE_PAGE);
    i.usage = USAGE;
    let c = m.initialize(&i, &mut h).unwrap();
    let count = layout::KEYS.len() + UNDERGLOW;
    assert_eq!(c.layout.leds.len(), count);
    assert_eq!(c.layout.width, u16::from(layout::WIDTH));
    assert!(c
        .layout
        .leds
        .iter()
        .all(|l| l.pos.0 < c.layout.width && l.pos.1 < c.layout.height));
    let mut colors = vec![Rgb::default(); count];
    colors[0] = Rgb { r: 1, g: 2, b: 3 };
    colors[layout::KEYS.len()] = Rgb { r: 4, g: 5, b: 6 };
    m.frame(&colors, &mut h).unwrap();
    assert_eq!(h.features, [stream_start(0xF0), stream_start(0xF1)]);
    assert_eq!(h.written.len(), 9);
    // Colour bytes run on across the 64-byte pages of the first six writes.
    let stream: Vec<u8> = h.written[..6]
        .iter()
        .flat_map(|p| p[1..].to_vec())
        .collect();
    let at = usize::from(layout::KEYS[0].0) * 3;
    assert_eq!(&stream[at..at + 3], &[1, 2, 3]);
    assert_eq!(&h.written[6][..4], &[0, 4, 5, 6]);
}

#[test]
fn colour_bytes_continue_across_pages() {
    let colors: Vec<Rgb> = (0..64)
        .map(|n| Rgb {
            r: n,
            g: 100,
            b: 200,
        })
        .collect();
    let p = pages(&colors, 2);
    // 64 data bytes end after the red byte of colour 21.
    assert_eq!(p[0][64], 21);
    assert_eq!(&p[1][1..3], &[100, 200]);
    assert!(layout::KEYS.iter().all(|k| usize::from(k.0) < 127));
}

#[test]
fn wrong_interface_and_frame_size_are_refused() {
    let mut m = Device::default();
    let mut h = Fake::default();
    assert!(m.initialize(&iface(VID, PID, 1), &mut h).is_err());
    assert!(m.frame(&[], &mut h).is_err());
    assert!(h.written.is_empty() && h.features.is_empty());
}
