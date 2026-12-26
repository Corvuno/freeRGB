//! Finds a further HID interface of the same physical device.
//!
//! VID and PID only name a model, so with two equal keyboards attached they
//! cannot tell whose interface is whose. The operating system can: on Linux by
//! the USB device a hidraw node hangs below, on Windows by the container ID.
//! Whatever is not certain is refused.
use crate::{HidError, HidInterfaceInfo};

/// Which interface to find. `usage: None` takes the lowest usage on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiblingRule {
    pub interface: i32,
    pub usage_page: u16,
    pub usage: Option<u16>,
}

/// The interface matching `rule` on the device that `main` belongs to, from a
/// fresh enumeration.
pub fn sibling(main: &HidInterfaceInfo, rule: SiblingRule) -> Result<HidInterfaceInfo, HidError> {
    find(&crate::enumerate()?, main, rule, physical_device)
}

fn collection(i: &HidInterfaceInfo) -> (i32, u16, u16) {
    (i.interface, i.usage_page, i.usage)
}

/// Keyboard and keypad collections carry what the user types.
fn is_typing(i: &HidInterfaceInfo) -> bool {
    i.usage_page == 0x01 && matches!(i.usage, 0x06 | 0x07)
}

fn find(
    list: &[HidInterfaceInfo],
    main: &HidInterfaceInfo,
    rule: SiblingRule,
    physical: impl Fn(&HidInterfaceInfo) -> Option<String>,
) -> Result<HidInterfaceInfo, HidError> {
    let refuse = |why: &str| Err(HidError::Sibling(why.into()));
    let same_model = |i: &&HidInterfaceInfo| i.vid == main.vid && i.pid == main.pid;
    // The path may belong to something else after a re-plug.
    if !list
        .iter()
        .any(|i| i.path == main.path && same_model(&i) && collection(i) == collection(main))
    {
        return refuse("the device is no longer attached");
    }
    let Some(device) = physical(main) else {
        return refuse("cannot tell which device the interface belongs to");
    };
    let group: Vec<_> = list
        .iter()
        .filter(same_model)
        .filter(|i| physical(i).as_ref() == Some(&device))
        .collect();
    // Two devices reported as one (Windows gives built-in devices the
    // computer's own container ID) show up as the same collection twice.
    let twice = |a: &HidInterfaceInfo| {
        group
            .iter()
            .any(|b| collection(a) == collection(b) && a.path != b.path)
    };
    if twice(main) {
        return refuse("two equal devices cannot be told apart");
    }
    let found = group
        .iter()
        .filter(|i| {
            i.interface == rule.interface
                && i.usage_page == rule.usage_page
                && rule.usage.is_none_or(|u| u == i.usage)
                && collection(i) != collection(main)
                && !is_typing(i)
        })
        .min_by_key(|i| i.usage);
    match found {
        Some(i) if twice(i) => refuse("two equal devices cannot be told apart"),
        Some(i) => Ok((*i).clone()),
        None => refuse("not found"),
    }
}

/// Stable while the device stays plugged in; `None` when it cannot be told.
#[cfg(target_os = "linux")]
fn physical_device(info: &HidInterfaceInfo) -> Option<String> {
    let node = info.path.strip_prefix("/dev/")?;
    if !node.starts_with("hidraw") || node.contains('/') {
        return None;
    }
    usb_device(
        &std::path::Path::new("/sys/class/hidraw")
            .join(node)
            .join("device"),
    )
}

/// The closest USB device above a sysfs directory. USB interfaces have no
/// `idVendor`, so the first directory that has one is the device, not a hub.
#[cfg(target_os = "linux")]
fn usb_device(sysfs: &std::path::Path) -> Option<String> {
    std::fs::canonicalize(sysfs)
        .ok()?
        .ancestors()
        .find(|d| d.join("idVendor").is_file())
        .map(|d| d.to_string_lossy().into_owned())
}

#[cfg(windows)]
fn physical_device(info: &HidInterfaceInfo) -> Option<String> {
    let _gate = crate::io_gate();
    let api = hidapi::HidApi::new().ok()?;
    let path = std::ffi::CString::new(info.path.clone()).ok()?;
    let id = api.open_path(&path).ok()?.get_container_id().ok()?;
    Some(format!(
        "{:08x}{:04x}{:04x}{:02x?}",
        id.data1, id.data2, id.data3, id.data4
    ))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn physical_device(_: &HidInterfaceInfo) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(path: &str, interface: i32, usage_page: u16, usage: u16) -> HidInterfaceInfo {
        HidInterfaceInfo {
            vid: 0x1e7d,
            pid: 0x3098,
            interface,
            usage_page,
            usage,
            manufacturer: None,
            product: None,
            serial: None,
            path: path.into(),
        }
    }

    const LED: SiblingRule = SiblingRule {
        interface: 3,
        usage_page: 0xff00,
        usage: None,
    };

    /// `a/...` and `b/...` are two devices; `?...` cannot be told.
    fn by_prefix(i: &HidInterfaceInfo) -> Option<String> {
        i.path.split_once('/').map(|p| p.0.to_owned())
    }

    fn path(
        list: &[HidInterfaceInfo],
        main: &HidInterfaceInfo,
        rule: SiblingRule,
    ) -> Result<String, String> {
        find(list, main, rule, by_prefix)
            .map(|i| i.path)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn two_equal_devices_each_get_their_own_interface() {
        // Enumeration order deliberately does not follow the devices.
        let list = [
            node("b/3", 3, 0xff00, 1),
            node("a/1", 1, 0xff01, 1),
            node("a/3", 3, 0xff00, 1),
            node("b/1", 1, 0xff01, 1),
        ];
        assert_eq!(path(&list, &list[1], LED).unwrap(), "a/3");
        assert_eq!(path(&list, &list[3], LED).unwrap(), "b/3");
        // The other device's interface is never a substitute.
        let missing = [list[0].clone(), list[1].clone(), list[3].clone()];
        assert!(path(&missing, &list[1], LED)
            .unwrap_err()
            .contains("not found"));
    }

    #[test]
    fn uncertain_or_changed_devices_are_refused() {
        let main = node("a/1", 1, 0xff01, 1);
        let led = node("a/3", 3, 0xff00, 1);
        // Unknown physical device, even if only one candidate exists.
        let unknown = node("unknown", 1, 0xff01, 1);
        assert!(path(&[unknown.clone(), led.clone()], &unknown, LED).is_err());
        assert!(path(&[main.clone(), node("unknown", 3, 0xff00, 1)], &main, LED).is_err());
        // Two devices reported as one.
        for twin in [node("a/1b", 1, 0xff01, 1), node("a/3b", 3, 0xff00, 1)] {
            assert!(path(&[main.clone(), led.clone(), twin], &main, LED)
                .unwrap_err()
                .contains("told apart"));
        }
        // Unplugged, or the path now names another model.
        assert!(path(std::slice::from_ref(&led), &main, LED).is_err());
        let mut other = main.clone();
        other.pid += 1;
        assert!(path(&[other, led], &main, LED).is_err());
    }

    #[test]
    fn usages_on_one_node_are_selected_and_typing_is_never_handed_out() {
        // Linux lists one hidraw node once per top-level collection.
        let list = [
            node("a/0", 1, 0xff00, 1),
            node("a/0", 1, 0xff00, 2),
            node("a/3", 3, 0x01, 0x06),
            node("a/3", 3, 0x01, 0x80),
        ];
        let rule = |interface, usage_page, usage| SiblingRule {
            interface,
            usage_page,
            usage,
        };
        assert_eq!(
            find(&list, &list[1], rule(1, 0xff00, Some(1)), by_prefix)
                .unwrap()
                .usage,
            1
        );
        // Never the main interface itself, never the keyboard collection.
        assert!(path(&list, &list[1], rule(1, 0xff00, Some(2))).is_err());
        assert!(path(&list, &list[1], rule(3, 1, Some(6))).is_err());
        assert_eq!(
            find(&list, &list[1], rule(3, 1, None), by_prefix)
                .unwrap()
                .usage,
            0x80
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_groups_by_the_usb_device_not_the_hub() {
        let root = std::env::temp_dir().join(format!("freergb-sibling-{}", std::process::id()));
        let hub = root.join("usb1/1-4");
        for device in ["1-4.1", "1-4.2"] {
            for interface in [1, 3] {
                std::fs::create_dir_all(
                    hub.join(format!("{device}/{device}:1.{interface}/0003:1E7D:3098")),
                )
                .unwrap();
            }
            std::fs::write(hub.join(device).join("idVendor"), "1e7d\n").unwrap();
        }
        std::fs::write(hub.join("idVendor"), "05e3\n").unwrap();
        let of = |d: &str, i: u8| usb_device(&hub.join(format!("{d}/{d}:1.{i}/0003:1E7D:3098")));
        assert_eq!(of("1-4.1", 1), of("1-4.1", 3));
        assert!(of("1-4.1", 1).unwrap().ends_with("/1-4.1"));
        assert_ne!(of("1-4.1", 1), of("1-4.2", 1));
        // A virtual device has no USB device above it.
        std::fs::create_dir_all(root.join("virtual/uhid/0003")).unwrap();
        assert_eq!(usb_device(&root.join("virtual/uhid/0003")), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
