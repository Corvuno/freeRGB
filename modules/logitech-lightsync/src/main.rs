// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech_lightsync::{DEVICES, INTERFACE, MAIN_USAGE, PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = DEVICES
            .iter()
            .map(|d| {
                serde_json::json!({
                    "name": d.name,
                    "kind": "mouse",
                    "vid": VID,
                    "pid": d.pid,
                    "interface": INTERFACE,
                    "usage_page": PAGE,
                    "usage": MAIN_USAGE,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_logitech_lightsync::Lightsync::default());
}
