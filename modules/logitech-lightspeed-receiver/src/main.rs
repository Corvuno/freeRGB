// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech_lightspeed_receiver::{Receiver, INTERFACE, PAGE, RECEIVERS, VID};

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let devices: Vec<_> = RECEIVERS
            .iter()
            .map(|(name, pid)| {
                serde_json::json!({"name": name, "kind": "mouse", "vid": VID, "pid": pid,
                    "interface": INTERFACE, "usage_page": PAGE, "usage": 1})
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(Receiver::default());
}
