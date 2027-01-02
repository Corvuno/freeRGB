//! Which HID interfaces are attached, without opening any of them.

/// Names of the attached interfaces, sorted; empty when unknown.
#[cfg(windows)]
pub fn attached() -> Vec<String> {
    freergb_storage_temp::attached_hid()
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
