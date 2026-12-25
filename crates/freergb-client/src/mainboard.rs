//! What Setup left behind about motherboard fans and sensors on Windows.
use std::path::Path;

/// Library folder of the motherboard support that Setup installed next to the
/// programs in `directory`. Only the pinned version at its fixed place counts.
pub fn installed_library(directory: &Path) -> Option<std::ffi::OsString> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(directory.join("mainboard-provider.json"))
        .ok()?
        .take(4097)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    let state: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if state["version"] != 1
        || state["enabled"] != true
        || state["library"] != freergb_core::lhm::LIBRARY_DIRECTORY
    {
        return None;
    }
    let library = directory.join(freergb_core::lhm::LIBRARY_DIRECTORY);
    library
        .join("LibreHardwareMonitorLib.dll")
        .is_file()
        .then(|| library.into_os_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_provider_requires_version_consent_fixed_path_and_runtime() {
        let directory =
            std::env::temp_dir().join(format!("freergb-launcher-provider-{}", std::process::id()));
        let library = directory.join(freergb_core::lhm::LIBRARY_DIRECTORY);
        let provider = |version: u8, enabled: bool, path: &str| {
            serde_json::json!({"version": version, "enabled": enabled, "library": path}).to_string()
        };
        std::fs::create_dir_all(&library).unwrap();
        assert!(installed_library(&directory).is_none());
        std::fs::write(
            library.join("LibreHardwareMonitorLib.dll"),
            b"test fixture, never loaded",
        )
        .unwrap();
        for state in [
            provider(2, true, freergb_core::lhm::LIBRARY_DIRECTORY),
            provider(1, false, freergb_core::lhm::LIBRARY_DIRECTORY),
            provider(1, true, "../../elsewhere"),
            provider(1, true, "providers/lhm-0.0.0"),
        ] {
            std::fs::write(directory.join("mainboard-provider.json"), state).unwrap();
            assert!(installed_library(&directory).is_none());
        }
        std::fs::write(
            directory.join("mainboard-provider.json"),
            provider(1, true, freergb_core::lhm::LIBRARY_DIRECTORY),
        )
        .unwrap();
        assert!(installed_library(&directory).is_some());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
