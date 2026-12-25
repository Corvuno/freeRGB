// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech::devices_table::DETECTORS;
use freergb_module_logitech::g502x;
use freergb_module_logitech::table::SUPPORTED_HANDLERS;

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // Only handlers with a ported protocol path. The detector matches on
        // vid and pid alone, so the list does too.
        let mut devices: Vec<_> = DETECTORS
            .iter()
            .filter(|d| SUPPORTED_HANDLERS.contains(&d.handler))
            .map(|d| {
                let name = if g502x::table::shares_receiver(d.vid, d.pid) {
                    "Logitech G915 or G502 X PLUS (Lightspeed receiver)"
                } else {
                    d.name
                };
                serde_json::json!({"name": name, "kind": "accessory", "vid": d.vid, "pid": d.pid})
            })
            .collect();
        // The receiver's row also serves the wireless G502 X PLUS; the cable is new.
        devices.extend(g502x::table::DETECTORS.iter().filter(|d| !d.receiver).map(
            |d| serde_json::json!({"name": d.name, "kind": "mouse", "vid": d.vid, "pid": d.pid}),
        ));
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_logitech::Logitech::default());
}
