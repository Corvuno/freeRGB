// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech_hidpp20::{table::DETECTORS, LogitechHidpp20};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = DETECTORS
            .iter()
            .map(|d| {
                serde_json::json!({"name": d.name, "kind": "mouse", "vid": d.vid, "pid": d.pid,
                    "interface": d.interface, "usage_page": d.usage_page, "usage": d.usage})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(LogitechHidpp20::default());
}
