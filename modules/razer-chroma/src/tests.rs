// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

/// Simulated Cobra: answers firmware queries, records every feature report.
#[derive(Default)]
struct FakeCobra {
    sent: Vec<Vec<u8>>,
}

impl Hid for FakeCobra {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("Razer devices use feature reports only")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("Razer devices use feature reports only")
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        assert_eq!(report.len(), REPORT_LEN);
        self.sent.push(report.to_vec());
        Ok(report.len())
    }
    fn get_feature(&mut self, prefix: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        assert_eq!((prefix, len), (&[0u8][..], REPORT_LEN));
        let mut reply = self.sent.last().unwrap().clone();
        reply[1] = report::STATUS_SUCCESS;
        reply[9] = 1;
        reply[10] = 4;
        Ok(reply)
    }
}

fn cobra() -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x1532,
        pid: 0x00A3,
        interface: 0,
        usage_page: 1,
        usage: 2,
        product: None,
    }
}

#[test]
fn cobra_initialize_frame_and_shutdown_send_upstream_sequence() {
    let mut module = RazerChroma::default();
    let mut hid = FakeCobra::default();
    let caps = module.initialize(&cobra(), &mut hid).unwrap();
    assert_eq!(caps.name, "Razer Cobra");
    assert_eq!(caps.firmware.as_deref(), Some("v1.4"));
    assert_eq!(caps.layout.leds.len(), 1);
    assert_eq!(caps.layout.leds[0].name, "Logo");
    // get firmware (00:81), brightness extended (0F:04, led 05, 255)
    assert_eq!(hid.sent[0][6..9], [0x02, 0x00, 0x81]);
    assert_eq!(hid.sent[1][6..12], [0x03, 0x0F, 0x04, 0x00, 0x05, 0xFF]);
    hid.sent.clear();
    module
        .frame(
            &[Rgb {
                r: 255,
                g: 0,
                b: 10,
            }],
            &mut hid,
        )
        .unwrap();
    assert_eq!(hid.sent.len(), 2);
    assert_eq!(hid.sent[0][2], 0x1F, "transaction id");
    assert_eq!(
        hid.sent[0][6..17],
        [0x08, 0x0F, 0x03, 0, 0, 0, 0, 0, 255, 0, 10]
    );
    assert_eq!(hid.sent[1][6..12], [0x0C, 0x0F, 0x02, 0x00, 0x00, 0x08]);
    for r in &hid.sent {
        assert_eq!(r[89], r[3..89].iter().fold(0, |a, b| a ^ b));
    }
    hid.sent.clear();
    module.shutdown(None, &mut hid).unwrap();
    assert!(hid.sent.is_empty(), "upstream sends nothing on shutdown");
}

#[test]
fn unsupported_device_fails_initialize_without_io() {
    let mut module = RazerChroma::default();
    let mut hid = FakeCobra::default();
    let mut interface = cobra();
    interface.pid = 0xFFFF;
    let error = module.initialize(&interface, &mut hid).unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert!(hid.sent.is_empty());
}

#[test]
fn every_supported_layout_is_valid_and_matches_the_device_matrix() {
    for device in devices_table::DEVICES
        .iter()
        .filter(|d| d.unsupported_reason().is_none())
    {
        let (layout, _) = layout(device);
        layout
            .validate()
            .unwrap_or_else(|e| panic!("{}: {e}", device.name));
        // Only a single row may leave columns without an LED.
        let cells = (device.rows * device.cols) as usize;
        assert!(
            layout.leds.len() == cells || (device.rows == 1 && layout.leds.len() < cells),
            "{}",
            device.name
        );
    }
}

#[test]
fn kraken_reports_are_byte_exact() {
    use crate::kraken::Kraken;
    let c = freergb_core::Rgb { r: 1, g: 2, b: 3 };
    let setup = Kraken::V3.setup();
    assert_eq!(&setup[0][..5], &[0x40, 1, 0, 0x0f, 8]);
    assert_eq!(&setup[1][..5], &[0x40, 2, 0, 0, 0xff]);
    let v3 = Kraken::V3.colors(&[c]);
    assert_eq!((v3.len(), &v3[..6]), (15, &[0x40u8, 3, 0, 1, 2, 3][..]));
    let v4 = Kraken::of("DetectRazerKrakenV4Controllers", 0x056c, 0x60).unwrap();
    let report = v4.colors(&[c; 9]);
    assert_eq!(report.len(), 64);
    assert_eq!(&report[..10], &[2, 0, 0x60, 0, 0, 0, 32, 0x0f, 3, 0x80]);
    assert_eq!(&report[14..18], &[8, 1, 2, 3]);
    assert_eq!(&report[62..], &[0, 0]);
}

#[test]
fn every_supported_single_row_device_has_room_for_its_leds() {
    let basilisk = crate::table::device(0x00e2).unwrap();
    assert!(basilisk.unsupported_reason().is_none());
    assert!(basilisk.led_count() < basilisk.cols as usize);
}

/// Replays the original C++ code: every report has to match, and reads get the
/// recorded answers.
struct Replay {
    steps: std::vec::IntoIter<(char, String)>,
}

impl Replay {
    fn section(name: &str) -> Self {
        let steps: Vec<_> = include_str!("../tests/data/upstream.txt")
            .lines()
            .skip_while(|l| l.strip_prefix("S ") != Some(name))
            .skip(1)
            .take_while(|l| !l.starts_with("S "))
            .filter(|l| !l.starts_with("T "))
            .map(|l| (l.chars().next().unwrap(), l[2..].to_owned()))
            .collect();
        Self {
            steps: steps.into_iter(),
        }
    }

    fn send(&mut self, kind: char, report: &[u8]) -> Result<usize, ModuleError> {
        let hex: String = report.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(self.steps.next(), Some((kind, hex)));
        Ok(report.len())
    }
}

impl Hid for Replay {
    fn write(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        self.send('W', report)
    }
    fn read(&mut self, len: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        let (kind, hex) = self.steps.next().unwrap();
        assert_eq!((kind, hex.len()), ('R', len * 2));
        Ok((0..len)
            .map(|n| u8::from_str_radix(&hex[n * 2..n * 2 + 2], 16).unwrap())
            .collect())
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<usize, ModuleError> {
        self.send('F', report)
    }
    fn get_feature(&mut self, _: &[u8], _: usize) -> Result<Vec<u8>, ModuleError> {
        panic!("not in these recordings")
    }
}

/// The colours the recording used.
fn pattern(leds: usize) -> Vec<Rgb> {
    (0..leds)
        .map(|n| Rgb {
            r: (n * 7 + 1) as u8,
            g: (n * 13 + 2) as u8,
            b: (n * 29 + 3) as u8,
        })
        .collect()
}

fn interface(pid: u16) -> InterfaceInfo {
    let d = devices_table::DETECTORS
        .iter()
        .find(|d| d.pid == pid)
        .unwrap();
    InterfaceInfo {
        vid: d.vid,
        pid,
        interface: d.interface.unwrap_or(0),
        usage_page: d.usage_page.unwrap_or(0),
        usage: d.usage.unwrap_or(0),
        product: None,
    }
}

#[test]
fn custom_devices_send_exactly_the_recorded_reports() {
    for (pid, leds) in [
        (0x0043, 2),
        (0x003E, 2),
        (0x0024, 1),
        (0x0025, 1),
        (0x0208, 1),
        (0x0207, 20),
    ] {
        let mut module = RazerChroma::default();
        let mut hid = FakeCobra::default();
        let caps = module.initialize(&interface(pid), &mut hid).unwrap();
        assert_eq!(caps.layout.leds.len(), leds, "{pid:04x}");
        // The recording starts after the firmware query.
        let mut replay = Replay::section(&format!("{pid:04x} mode"));
        for report in &hid.sent[1..] {
            replay.send('F', report).unwrap();
        }
        assert_eq!(replay.steps.next(), None);

        let mut colors = pattern(leds);
        if pid == 0x0043 {
            // Upstream gives the first colour, named "Logo", to the wheel.
            colors.swap(0, 1);
        }
        let mut replay = Replay::section(&format!("{pid:04x} frame"));
        module.frame(&colors, &mut replay).unwrap();
        assert_eq!(replay.steps.next(), None);
    }
}

#[test]
fn hanbo_sends_exactly_the_recorded_reports() {
    let mut module = RazerChroma::default();
    let mut replay = Replay::section("0f35 mode");
    let caps = module.initialize(&interface(0x0F35), &mut replay).unwrap();
    assert_eq!(replay.steps.next(), None);
    assert_eq!(caps.firmware.as_deref(), Some("1.2.3"));
    let mut replay = Replay::section("0f35 frame");
    module.frame(&pattern(70), &mut replay).unwrap();
    assert_eq!(replay.steps.next(), None);
}
