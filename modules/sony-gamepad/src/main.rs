// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let devices: Vec<_> = freergb_module_sony_gamepad::devices_table::DETECTORS
            .iter()
            .map(|d| serde_json::json!({"name": d.name, "kind": "accessory", "vid": d.vid, "pid": d.pid}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_sony_gamepad::SonyGamepad::default());
}
