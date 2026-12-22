// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

/// Simulated keyboard: answers the firmware query, records feature reports.
#[derive(Default)]
struct Fake {
    sent: Vec<Vec<u8>>,
}

impl Hid for Fake {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("Razer devices use feature reports only")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("Razer devices use feature reports only")
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        assert_eq!(report.len(), REPORT_LEN);
        assert_eq!(report[89], report[3..89].iter().fold(0, |a, b| a ^ b));
        self.sent.push(report.to_vec());
        Ok(report.len())
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        let mut reply = self.sent.last().unwrap().clone();
        reply[1] = 0x02;
        Ok(reply)
    }
}

fn interfaces() -> impl Iterator<Item = InterfaceInfo> {
    DETECTORS.iter().map(|d| InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface.unwrap_or(0),
        usage_page: d.usage_page.unwrap_or(0),
        usage: d.usage.unwrap_or(0),
        product: None,
    })
}

/// Every claimed keyboard: initialize, one full frame, shutdown.
#[test]
fn every_claimed_keyboard_runs_a_full_simulated_sequence() {
    let mut claimed = 0;
    for interface in interfaces() {
        let Some(device) = identify(&interface).0 else {
            continue;
        };
        claimed += 1;
        let mut module = RazerKeyboard::default();
        let mut hid = Fake::default();
        let caps = module.initialize(&interface, &mut hid).unwrap();
        caps.layout.validate().unwrap();
        assert_eq!(
            caps.layout.leds.len(),
            device.led_count(),
            "{}",
            device.name
        );
        assert_eq!(hid.sent.len(), 2, "firmware query and brightness");
        hid.sent.clear();
        let colors = vec![Rgb { r: 1, g: 2, b: 3 }; device.led_count()];
        module.frame(&colors, &mut hid).unwrap();
        assert_eq!(hid.sent.len(), device.rows as usize + 1, "{}", device.name);
        assert!(module.frame(&colors[1..], &mut hid).is_err());
        hid.sent.clear();
        module.shutdown(None, &mut hid).unwrap();
        assert!(hid.sent.is_empty());
    }
    assert!(claimed > 0);
}

/// Each device is served by exactly one of the two Razer modules.
#[test]
fn never_overlaps_with_razer_chroma() {
    for interface in interfaces() {
        assert!(!(identify(&interface).1.supported && table::identify(&interface).1.supported));
    }
}

#[test]
fn huntsman_elite_frame_is_byte_exact() {
    let interface = interfaces().find(|i| i.pid == 0x0226 && identify(i).0.is_some());
    let interface = interface.expect("Huntsman Elite");
    let device = identify(&interface).0.unwrap();
    let mut module = RazerKeyboard::default();
    let mut hid = Fake::default();
    module.initialize(&interface, &mut hid).unwrap();
    hid.sent.clear();
    let colors = vec![Rgb { r: 9, g: 8, b: 7 }; device.led_count()];
    module.frame(&colors, &mut hid).unwrap();
    assert_eq!(device.matrix, Matrix::Extended);
    let stop = (device.cols - 1) as u8;
    let size = 5 + device.cols as u8 * 3;
    // size, class 0x0F, command 0x03, 2 unused, row, start, stop, colours
    assert_eq!(
        hid.sent[0][6..17],
        [size, 0x0F, 0x03, 0, 0, 0, 0, stop, 9, 8, 7]
    );
    assert_eq!(hid.sent[1][11], 1, "second row index");
}
