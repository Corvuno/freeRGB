// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::sdk::{Hid, Module};
use freergb_module_api::{InterfaceInfo, ModuleError};

#[derive(Default)]
struct Fake {
    features: Vec<Vec<u8>>,
    model: u8,
}
impl Hid for Fake {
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
    fn get_feature(&mut self, prefix: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        assert_eq!((prefix, len), (&[0x06u8][..], 520));
        let mut answer = vec![0; len];
        answer[13] = self.model;
        Ok(answer)
    }
}

#[test]
fn inventory_is_complete() {
    // upstream: 13 unique detector rows; the branch version listed 26 (duplicated).
    assert_eq!(crate::devices_table::DETECTORS.len(), 13);
    assert!(crate::devices_table::DETECTORS
        .iter()
        .all(|d| d.vid == 0x258a));
}

fn info_for(row: usize) -> InterfaceInfo {
    let d = &crate::devices_table::DETECTORS[row];
    InterfaceInfo {
        vid: d.vid,
        pid: d.pid,
        interface: d.interface as i32,
        usage_page: d.usage_page,
        usage: 1,
        product: None,
    }
}

#[test]
fn only_the_010c_keyboard_is_supported() {
    for row in 0..crate::devices_table::DETECTORS.len() {
        let id = crate::table::identify(&info_for(row));
        assert_eq!(
            id.supported,
            crate::devices_table::DETECTORS[row].pid == 0x010c,
            "row {row}"
        );
        assert_eq!(id.reason.is_none(), id.supported);
    }
}

fn keyboard_info() -> InterfaceInfo {
    let row = crate::devices_table::DETECTORS
        .iter()
        .position(|d| d.pid == 0x010c)
        .unwrap();
    info_for(row)
}

#[test]
fn unsupported_and_unknown_models_get_no_colours() {
    let mut m = crate::Sinowealth::default();
    let mut h = Fake::default();
    assert!(m.initialize(&info_for(0), &mut h).is_err());
    assert!(h.features.is_empty());
    h.model = 0x77;
    assert!(m.initialize(&keyboard_info(), &mut h).is_err());
    assert_eq!(h.features.len(), 1, "only the model query");
    assert!(m.frame(&[], &mut h).is_err());
}

#[test]
fn direct_frame_places_colours_at_the_hardware_index() {
    let mut m = crate::Sinowealth::default();
    let mut h = Fake {
        model: 205,
        ..Fake::default()
    };
    let caps = m.initialize(&keyboard_info(), &mut h).unwrap();
    assert_eq!(caps.name, "AULA F75");
    assert_eq!(&h.features[0][..7], &[6, 0x82, 1, 0, 1, 0, 6]);
    assert_eq!(h.features[0].len(), 520);
    let mut colors = vec![freergb_core::Rgb::default(); caps.layout.leds.len()];
    colors[1] = freergb_core::Rgb { r: 1, g: 2, b: 3 };
    m.frame(&colors, &mut h).unwrap();
    let report = &h.features[1];
    assert_eq!(report.len(), 520);
    assert_eq!(&report[..8], &[6, 8, 0, 0, 1, 0, 0x7a, 1]);
    // the second key of the F75 table is F1, hardware index 12
    assert_eq!(caps.layout.leds[1].name, "Key: F1");
    assert_eq!(&report[44..47], &[1, 2, 3]);
    assert_eq!(report[8..].iter().filter(|b| **b != 0).count(), 3);
}

#[test]
fn every_layout_fits_the_report_and_its_matrix() {
    for k in crate::keyboards::KEYBOARDS {
        let mut seen = std::collections::HashSet::new();
        for &(index, x, y, _) in k.keys {
            assert!(seen.insert(index), "{}", k.name);
            assert!(8 + usize::from(index) * 3 + 3 <= 520);
            assert!(u16::from(x) < k.width && u16::from(y) < k.height);
        }
    }
}
