// SPDX-License-Identifier: GPL-2.0-or-later
//! Other lighting programs. They may not wait for the lock that is shared on
//! the memory bus, so these programs never use the bus beside them.

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

/// Parts of names of programs that may drive RAM lighting themselves.
const LIGHTING: [&str; 10] = [
    "aura",
    "openrgb",
    "signalrgb",
    "icue",
    "armoury",
    "asus_framework",
    "lightingservice",
    "aacambient",
    "trident",
    "mysticlight",
];

fn drives_lights(program: &str) -> bool {
    let name = program.to_lowercase();
    // ASUS Aura runs one part per kind of device, such as
    // Aac3572DramHal_x86.exe for RAM. They can run without LightingService.
    (name.starts_with("aac") && name.contains("hal"))
        || LIGHTING.iter().any(|part| name.contains(part))
}

/// Programs running now that may drive RAM lighting as well.
pub fn lighting_programs() -> Result<Vec<String>, String> {
    // SAFETY: the entry carries its size as required, the handle is closed below.
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return Err("Could not see which programs are running.".into());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut names = Vec::new();
        let mut more = Process32FirstW(list, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if drives_lights(&name) && !names.contains(&name) {
                names.push(name);
            }
            more = Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_that_may_drive_ram_lighting_are_noticed() {
        for name in [
            "OpenRGB.exe",
            "SignalRgbService.exe",
            "LightingService.exe",
            "Aac3572DramHal_x86.exe",
            "Aac3572MbHal_x86.exe",
            "AacKingstonDramHal_x64.exe",
            "AuraServiceSetting.exe",
        ] {
            assert!(drives_lights(name), "{name}");
        }
        for name in [
            "freergbd.exe",
            "lghub_agent.exe",
            "HWiNFO64.EXE",
            "AsusFanControlService.exe",
            "audiodg.exe",
        ] {
            assert!(!drives_lights(name), "{name}");
        }
    }
}
