//! Which HID interfaces are attached, without opening any of them.

/// Names of the attached interfaces, sorted; empty when unknown.
#[cfg(windows)]
pub fn attached() -> Vec<String> {
    use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
    // Every HID interface ever seen has a key here, and `Linked` is 1 while it
    // is attached.
    const HID: &str =
        r"SYSTEM\CurrentControlSet\Control\DeviceClasses\{4d1e55b2-f16f-11cf-88cb-001111000030}";
    let Ok(class) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(HID) else {
        return Vec::new();
    };
    let linked = |name: &String| {
        class
            .open_subkey(format!(r"{name}\#\Control"))
            .and_then(|k| k.get_value::<u32, _>("Linked"))
            .is_ok_and(|v| v == 1)
    };
    let mut names: Vec<String> = class.enum_keys().flatten().filter(linked).collect();
    names.sort();
    names
}

/// Names of the attached interfaces, sorted; empty when unknown.
#[cfg(target_os = "linux")]
pub fn attached() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
        return Vec::new();
    };
    // The link target holds a number that is new for every connection.
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn attached() -> Vec<String> {
    Vec::new()
}
