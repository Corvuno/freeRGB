// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;
use std::collections::VecDeque;

/// Port 1 is Gen 1, port 2 has one Gen 2 device, port 3 is an empty Gen 2 port.
#[derive(Default)]
struct Fake {
    writes: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
}

impl Hid for Fake {
    fn write(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        self.writes.push(b.to_vec());
        if b[1] == PAGE {
            let mut r = vec![0u8; 64];
            r[..3].copy_from_slice(&[PAGE, b[2], RESPONSE]);
            r[3] = b[4];
            match (b[2], b[4]) {
                (CMD_GENERATION, outer) => r[4] = u8::from(outer == 1),
                (CMD_GEN1_GEOMETRY, _) => r[4..6].copy_from_slice(&[3, 20]),
                (CMD_GEN2_TOPOLOGY, 2) => r[4..7].copy_from_slice(&[1, 4, 16]),
                _ => {}
            }
            self.replies.push_back(r);
        }
        Ok(b.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(self.replies.pop_front().unwrap_or_default())
    }
    fn send_feature(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("feature reports are not used")
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("feature reports are not used")
    }
}

fn info(interface: i32) -> InterfaceInfo {
    InterfaceInfo {
        vid: VID,
        pid: 0x0173,
        interface,
        usage_page: 0xff01,
        usage: 1,
        product: None,
    }
}

#[test]
fn reads_topology_streams_and_releases() {
    let mut m = Gen2::default();
    let mut h = Fake::default();
    let caps = m.initialize(&info(1), &mut h).unwrap();
    assert_eq!(caps.zones.len(), 2);
    assert_eq!(caps.layout.leds.len(), 36);
    // Initialisation only reads.
    assert!(h.writes.iter().all(|w| w[1] == PAGE && w[3] == READ));
    h.writes.clear();
    m.frame(&[Rgb { r: 1, g: 2, b: 3 }; 36], &mut h).unwrap();
    // Two mode switches, seven black frames, two targets, three reports each.
    assert_eq!(h.writes.len(), 2 + 7 * 3 + 2 * 3);
    assert_eq!(&h.writes[0][..5], &[0, PAGE, CMD_REALTIME_MODE, WRITE, 1]);
    let last = &h.writes[h.writes.len() - 3];
    assert_eq!(&last[..9], &[0, 0, 9, 2, 4, 60, 1, 2, 3]);
    h.writes.clear();
    m.shutdown(None, &mut h).unwrap();
    assert_eq!(h.writes.len(), 1);
    assert_eq!(&h.writes[0][1..5], &[PAGE, CMD_REALTIME_MODE, WRITE, 0]);
}

#[test]
fn other_interfaces_are_refused_without_io() {
    let mut h = Fake::default();
    assert!(Gen2::default().initialize(&info(0), &mut h).is_err());
    assert!(h.writes.is_empty());
}

#[test]
fn colour_bytes_continue_across_reports() {
    let colors: Vec<Rgb> = (0..60).map(|n| Rgb { r: n, g: n, b: n }).collect();
    let r = realtime_reports(1, 0, &colors);
    // Byte 59 of the data is blue of LED 19, byte 121 is green of LED 40.
    assert_eq!((r[1][1], r[1][3]), (1, 19));
    assert_eq!((r[2][1], r[2][3], r[2][61]), (0x82, 40, 59));
}
