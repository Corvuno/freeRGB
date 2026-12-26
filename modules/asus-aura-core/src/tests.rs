// SPDX-License-Identifier: GPL-2.0-or-later
use super::*;

fn iface(pid: u16) -> InterfaceInfo {
    InterfaceInfo {
        vid: 0x0b05,
        pid,
        interface: 0,
        usage_page: 0xff31,
        usage: 0x79,
        product: None,
    }
}

fn board(name: &str) -> PlatformIdentity {
    PlatformIdentity {
        board_name: Some(name.into()),
        ..PlatformIdentity::default()
    }
}

/// Simulated laptop: feature reports only.
#[derive(Default)]
struct Fake {
    sent: Vec<Vec<u8>>,
    layout: u8,
}
impl Hid for Fake {
    fn write(&mut self, _: &[u8]) -> Result<usize, ModuleError> {
        panic!("output reports are not used")
    }
    fn read(&mut self, _: usize, _: i32) -> Result<Vec<u8>, ModuleError> {
        panic!("input reports are not used")
    }
    fn send_feature(&mut self, b: &[u8]) -> Result<usize, ModuleError> {
        assert_eq!(b[0], 0x5d);
        // Never store colours, never touch the boot and sleep settings.
        assert!(!matches!(b[1], 0xb4 | 0xbd));
        self.sent.push(b.to_vec());
        Ok(b.len())
    }
    fn get_feature(&mut self, prefix: &[u8], len: usize) -> Result<Vec<u8>, ModuleError> {
        assert_eq!((prefix, len), (&[0x5d][..], 64));
        let mut reply = vec![0; len];
        reply[12] = self.layout;
        Ok(reply)
    }
}

const RED: Rgb = Rgb { r: 9, g: 8, b: 7 };

#[test]
fn zone_keyboards_get_four_colours_and_one_set() {
    for pid in [0x1854, 0x1866, 0x1869] {
        let (mut m, mut h) = (AsusAuraCore::default(), Fake::default());
        let caps = m.initialize(&iface(pid), &mut h).unwrap();
        assert_eq!(caps.layout.leds.len(), 4);
        assert!(h.sent.is_empty());
        let mut colors = [Rgb { r: 1, g: 2, b: 3 }; 4];
        colors[3] = RED;
        m.frame(&colors, &mut h).unwrap();
        assert_eq!(h.sent.len(), 5);
        assert!(h.sent.iter().all(|p| p.len() == 17));
        assert_eq!(h.sent[0][..9], [0x5d, 0xb3, 1, 0, 1, 2, 3, 0xff, 0]);
        assert_eq!(h.sent[3][..9], [0x5d, 0xb3, 4, 0, 9, 8, 7, 0xff, 0]);
        assert_eq!(h.sent[4][..3], [0x5d, 0xb5, 0]);
        // The same colours again send nothing.
        m.frame(&colors, &mut h).unwrap();
        assert_eq!(h.sent.len(), 5);
        assert!(m.frame(&colors[..3], &mut h).is_err());
    }
}

#[test]
fn laptops_are_chosen_by_their_mainboard() {
    let supported = |pid, name| table::identify(&iface(pid), Some(&board(name))).supported;
    assert!(supported(0x19b6, "G533ZW"));
    assert!(!supported(0x19b6, "G634JZ"));
    let family = |pid, name| table::family(&iface(pid), Some(&board(name)));
    assert_eq!(family(0x1866, "G733QR"), Some(Family::Laptop("G733QR")));
    assert_eq!(family(0x1866, "G512LI"), Some(Family::Zones));
    assert_eq!(family(0x1854, "G733QR"), Some(Family::Zones));
    // Without a mainboard name nothing is sent to a 0x19B6.
    let (mut m, mut h) = (AsusAuraCore::default(), Fake::default());
    assert!(m.initialize(&iface(0x19b6), &mut h).is_err());
    let mut other = iface(0x1866);
    other.usage = 0x76;
    assert!(m.initialize(&other, &mut h).is_err());
    assert!(!m.identify(&other).supported);
    assert!(h.sent.is_empty());
}

#[test]
fn every_laptop_runs_a_frame() {
    for laptop in LAPTOPS {
        let (mut m, mut h) = (AsusAuraCore::default(), Fake::default());
        h.layout = if laptop.iso { 2 } else { 1 };
        let caps = m
            .initialize_with_platform(&iface(0x19b6), None, Some(&board(laptop.board)), &mut h)
            .unwrap();
        caps.layout.validate().unwrap();
        assert_eq!(caps.layout.leds.len(), laptop.keys.len());
        assert_eq!(
            caps.zones.iter().map(|z| z.leds).sum::<usize>(),
            laptop.keys.len()
        );
        let start: Vec<_> = h.sent.iter().map(|p| p[1..6].to_vec()).collect();
        assert_eq!(
            start,
            [
                [0x05, 0x20, 0x31, 0, 0x10],
                [0xba, 0xc5, 0xc4, 3, 0],
                [0xbc, 0, 0, 0, 0]
            ]
        );
        h.sent.clear();
        m.frame(&vec![RED; laptop.keys.len()], &mut h).unwrap();
        assert_eq!(h.sent.len(), 12);
        assert!(h.sent.iter().all(|p| p.len() == 64));
        assert_eq!(h.sent[1][..9], [0x5d, 0xbc, 0, 1, 1, 1, 16, 16, 0]);
        assert_eq!(h.sent[10][..9], [0x5d, 0xbc, 0, 1, 1, 1, 160, 7, 0]);
        assert_eq!(h.sent[11][..9], [0x5d, 0xbc, 0, 1, 4, 0, 0, 0, 0]);
        let lit = h.sent.iter().flat_map(|p| p[9..].chunks(3));
        let slots: std::collections::BTreeSet<u8> = laptop.keys.iter().map(|k| k.0).collect();
        assert_eq!(lit.filter(|c| *c == [9, 8, 7]).count(), slots.len());
        assert!(m.frame(&[RED], &mut h).is_err());
    }
}
