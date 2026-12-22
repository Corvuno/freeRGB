//! Which USB device an OpenRGB controller is, from its location text.
//!
//! OpenRGB and freeRGB must never drive the same USB device. A location that
//! cannot be resolved is therefore [`Usb::Unknown`], not "no USB device".
use crate::Controller;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usb {
    /// Vendor and product id.
    Device(u16, u16),
    /// Reached over another bus (I2C, network, serial port).
    NotUsb,
    Unknown,
}

const DRAM: i32 = 1;
const GPU: i32 = 2;

/// `hid`: OS path, vendor and product id of every HID interface.
/// `sysfs`: `/sys/bus/usb/devices` on Linux.
pub fn identify(c: &Controller, hid: &[(String, u16, u16)], sysfs: &Path) -> Usb {
    let location = c.location.trim();
    let lower = location.to_ascii_lowercase();
    if matches!(c.kind, DRAM | GPU)
        || ["i2c", "/dev/i2c", "smbus", "pci", "ip:", "com", "/dev/tty"]
            .iter()
            .any(|p| lower.starts_with(p))
    {
        return Usb::NotUsb;
    }
    let path = lower.strip_prefix("hid:").unwrap_or(&lower).trim();
    if path.is_empty() {
        return Usb::Unknown;
    }
    if let Some((_, vid, pid)) = hid.iter().find(|(p, ..)| p.eq_ignore_ascii_case(path)) {
        return Usb::Device(*vid, *pid);
    }
    windows_path(path)
        .or_else(|| kernel_hid_name(path))
        .or_else(|| libusb_path(path, sysfs))
        .map_or(Usb::Unknown, |(vid, pid)| Usb::Device(vid, pid))
}

fn hex4(text: &str) -> Option<u16> {
    let digits = text.get(..4)?;
    digits
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| u16::from_str_radix(digits, 16).ok())?
}

/// `\\?\hid#vid_1b1c&pid_1bfd&mi_01#...`
fn windows_path(path: &str) -> Option<(u16, u16)> {
    let after = |key: &str| hex4(path.split_once(key)?.1);
    Some((after("vid_")?, after("pid_")?))
}

/// `/sys/bus/hid/drivers/x/0003:1532:0228.0004` (bus, vendor, product, number)
fn kernel_hid_name(path: &str) -> Option<(u16, u16)> {
    let mut parts = path.rsplit('/').next()?.split(':');
    let (bus, vid, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let (pid, number) = rest.split_once('.')?;
    let exact = |s: &str| s.len() == 4 && parts_are_hex(s);
    (exact(bus) && exact(vid) && exact(pid) && parts_are_hex(number))
        .then(|| Some((hex4(vid)?, hex4(pid)?)))?
}

fn parts_are_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// libusb paths: `1-4.2:1.0` (port chain) or `0001:0005:00` (bus and address).
fn libusb_path(path: &str, sysfs: &Path) -> Option<(u16, u16)> {
    let read = |dir: &Path, file: &str| {
        std::fs::read_to_string(dir.join(file))
            .ok()
            .map(|s| s.trim().to_owned())
    };
    let ids = |dir: &Path| {
        Some((
            hex4(&read(dir, "idVendor")?)?,
            hex4(&read(dir, "idProduct")?)?,
        ))
    };
    let (first, rest) = path.split_once(':')?;
    if first.contains('-') {
        let port = first
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'.'));
        return port.then(|| ids(&sysfs.join(first)))?;
    }
    let bus = u32::from_str_radix(first, 16).ok()?;
    let address = u32::from_str_radix(rest.split(':').next()?, 16).ok()?;
    std::fs::read_dir(sysfs).ok()?.flatten().find_map(|entry| {
        let dir = entry.path();
        let number = |file| read(&dir, file)?.parse::<u32>().ok();
        (number("busnum")? == bus && number("devnum")? == address).then(|| ids(&dir))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(kind: i32, location: &str) -> Controller {
        Controller {
            kind,
            location: location.into(),
            ..crate::sim::controller("Test", 1)
        }
    }

    #[test]
    fn locations_resolve_or_stay_unknown() {
        let root = std::env::temp_dir().join(format!("freergb-openrgb-usb-{}", std::process::id()));
        let port = root.join("1-4.2");
        std::fs::create_dir_all(&port).unwrap();
        for (file, text) in [
            ("idVendor", "1532\n"),
            ("idProduct", "00a3\n"),
            ("busnum", "1\n"),
            ("devnum", "17\n"),
        ] {
            std::fs::write(port.join(file), text).unwrap();
        }
        let hid = vec![("/dev/hidraw3".to_owned(), 0x1b1c, 0x1bfd)];
        let cases = [
            ("HID: /dev/hidraw3", Usb::Device(0x1b1c, 0x1bfd)),
            ("HID: /dev/hidraw4", Usb::Unknown),
            (
                r"HID: \\?\HID#VID_0B05&PID_19AF&MI_02#8&1&0&0000#{4d1e}",
                Usb::Device(0x0b05, 0x19af),
            ),
            (
                "/sys/bus/hid/drivers/razerkbd/0003:1532:0228.0004",
                Usb::Device(0x1532, 0x0228),
            ),
            ("HID: 1-4.2:1.0", Usb::Device(0x1532, 0x00a3)),
            ("HID: 1-9:1.0", Usb::Unknown),
            ("HID: ../1-4.2:1.0", Usb::Unknown),
            ("HID: 0001:0011:00", Usb::Device(0x1532, 0x00a3)),
            ("HID: 0002:0011:00", Usb::Unknown),
            ("I2C: /dev/i2c-1, address 0x27", Usb::NotUsb),
            ("IP: 192.168.1.4", Usb::NotUsb),
            ("COM3", Usb::NotUsb),
            ("", Usb::Unknown),
            ("something new", Usb::Unknown),
        ];
        for (location, expected) in cases {
            assert_eq!(
                identify(&at(5, location), &hid, &root),
                expected,
                "{location}"
            );
        }
        assert_eq!(identify(&at(GPU, ""), &hid, &root), Usb::NotUsb);
        std::fs::remove_dir_all(root).unwrap();
    }
}
