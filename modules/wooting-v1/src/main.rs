// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_wooting_v1::devices_table::{LEGACY, OLD_VID, USAGE_PAGE_V1};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // Legacy V1 devices: one row per PID, VID 03EB, usage page 0x1337, interface 0 on every OS.
        let devices: Vec<_> = LEGACY
            .iter()
            .map(|(pid, name)| serde_json::json!({"name": name, "kind": "keyboard", "vid": OLD_VID, "pid": pid, "interface": 0, "usage_page": USAGE_PAGE_V1}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_wooting_v1::WootingV1::default());
}
