// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech_hidpp_mouse::{LogitechMouse, DEVICES, MAIN_USAGE, PAGE, VID};

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // The interface number stays out, so that Windows and Linux list the
        // same; `identify` checks it.
        let devices: Vec<_> = DEVICES
            .iter()
            .map(|d| {
                serde_json::json!({"name": d.name, "kind": d.kind, "vid": VID, "pid": d.pid,
                    "usage_page": PAGE, "usage": MAIN_USAGE})
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(LogitechMouse::default());
}
