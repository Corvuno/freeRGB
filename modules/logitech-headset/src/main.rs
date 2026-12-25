// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech_headset::{Headset, DEVICES, VID};
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // The interface is left out so that the list is the same on every system;
        // `identify` filters on it.
        let devices: Vec<_> = DEVICES
            .iter()
            .map(|&(pid, name)| {
                serde_json::json!({"name": name, "kind": "headset", "vid": VID, "pid": pid})
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(Headset::default());
}
