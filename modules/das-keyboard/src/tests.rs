// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_core::Rgb;
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};
use std::collections::VecDeque;

#[derive(Default)]
struct Dev {
    sent: Vec<Vec<u8>>,
    replies: VecDeque<[u8; 8]>,
}

impl Hid for Dev {
    fn delay_ms(&mut self, _: u64) -> Result<(), ModuleError> {
        Ok(())
    }
    fn write(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        Ok(r.len())
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        Ok(vec![])
    }
    fn send_feature(&mut self, r: &[u8]) -> Result<usize, ModuleError> {
        self.sent.push(r.to_vec());
        Ok(r.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        Ok(self.replies.pop_front().unwrap_or([0; 8]).to_vec())
    }
}

fn info(pid: u16, usage_page: u16, usage: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x24f0,
        pid,
        interface: 1,
        usage_page,
        usage,
        product: None,
    }
}

/// Data reports for a reply whose payload is `skip` (2 bytes) + `text`.
/// Every report starts with flag 1, the size byte follows, and the XOR of all
/// bytes must be zero, as upstream ReceiveData checks.
fn handshake_reports(text: &[u8]) -> Vec<[u8; 8]> {
    let payload_len = 2 + text.len();
    let size = payload_len + 1;
    let mut body = [0u8; 32];
    body[0] = 1;
    body[1] = size as u8;
    body[2..4].copy_from_slice(&[0, 0]);
    body[4..4 + text.len()].copy_from_slice(text);
    for k in [8usize, 16, 24] {
        body[k] = 1;
    }
    let last = body.len() - 1;
    body[last] = 0;
    let x = body.iter().fold(0u8, |a, b| a ^ b);
    body[last] = x;
    body.chunks(8)
        .map(|c| {
            let mut r = [0u8; 8];
            r.copy_from_slice(c);
            r
        })
        .collect()
}

#[test]
fn inventory_matches_upstream_detectors() {
    assert_eq!(crate::devices_table::DETECTORS.len(), 3);
    // Q4 needs usage page 1 / usage 0x80; Q5 and Q5S match on interface 1 alone.
    assert!(crate::table::identify(&info(0x2037, 1, 0x80)).supported);
    assert!(!crate::table::identify(&info(0x2037, 0x0c, 0x01)).supported);
    assert!(crate::table::identify(&info(0x2020, 0, 0)).supported);
    assert!(crate::table::identify(&info(0x209a, 0, 0)).supported);
}

#[test]
fn handshake_and_frame_send_changed_keys_then_apply() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    for r in handshake_reports(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ") {
        h.replies.push_back(r);
    }
    h.replies.push_back([0u8; 8]); // end flag for the handshake read
    let caps = m.initialize(&info(0x2020, 0, 0), &mut h).unwrap();
    assert_eq!(caps.layout.leds.len(), crate::LED_COUNT);
    assert!(caps.firmware.is_some());
    h.sent.clear();

    let frame = vec![Rgb { r: 1, g: 2, b: 3 }; crate::LED_COUNT];
    // no replies queued: apply read returns zeros and is ignored
    m.frame(&frame, &mut h).unwrap();
    // 131 colour reports + 1 apply
    assert_eq!(h.sent.len(), crate::LED_COUNT + 1);
    assert_eq!(h.sent.last().unwrap()[1..5], [0xEA, 0x03, 0x78, 0x0A]);

    // same colours again: only the apply is sent
    h.sent.clear();
    m.frame(&frame, &mut h).unwrap();
    assert_eq!(h.sent.len(), 1);
}

#[test]
fn missing_handshake_is_an_error() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    assert!(m.initialize(&info(0x2020, 0, 0), &mut h).is_err());
}

#[test]
fn key_layout_is_valid() {
    let leds: Vec<freergb_core::Led> = (0..crate::LED_COUNT)
        .map(|n| freergb_core::Led {
            name: format!("Key {n}"),
            pos: crate::layout::POS[n],
        })
        .collect();
    let layout = freergb_core::LedLayout {
        width: crate::layout::WIDTH,
        height: crate::layout::HEIGHT,
        leds,
    };
    assert!(layout.validate().is_ok());
}

#[test]
fn short_firmware_text_is_refused_like_upstream() {
    let mut m = crate::A::default();
    let mut h = Dev::default();
    for r in handshake_reports(b"ABCD") {
        h.replies.push_back(r);
    }
    h.replies.push_back([0u8; 8]);
    assert!(m.initialize(&info(0x2020, 0, 0), &mut h).is_err());
}
