// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech::devices_table::DETECTORS;
use freergb_module_logitech::table::SUPPORTED_HANDLERS;

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // Only handlers with a ported protocol path. The detector matches on
        // vid and pid alone, so the list does too.
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter(|d| SUPPORTED_HANDLERS.contains(&d.handler))
            .map(|d| serde_json::json!({"name": d.name, "kind": "accessory", "vid": d.vid, "pid": d.pid}))
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_logitech::Logitech::default());
}
