// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_logitech::devices_table::DETECTORS;
use freergb_module_logitech::g502x;
use freergb_module_logitech::table::SUPPORTED_HANDLERS;

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // Only handlers with a ported protocol path. The detectors match on vid and
        // pid alone, so the list does too. The G502 X PLUS has several interfaces;
        // without the one that carries the lighting, each would count as a device.
        let mut devices: Vec<_> = DETECTORS
            .iter()
            .filter(|d| SUPPORTED_HANDLERS.contains(&d.handler))
            .map(|d| match g502x::table::shared_receiver(d.vid, d.pid) {
                Some(r) => serde_json::json!({
                    "name": "Logitech G915 or G502 X PLUS (Lightspeed receiver)",
                    "kind": "accessory", "vid": r.vid, "pid": r.pid,
                    "interface": r.interface, "usage_page": r.usage_page, "usage": r.usage,
                }),
                None => serde_json::json!({
                    "name": d.name, "kind": "accessory", "vid": d.vid, "pid": d.pid,
                }),
            })
            .collect();
        // The receiver's row also serves the wireless G502 X PLUS; the cable is new.
        devices.extend(
            g502x::table::DETECTORS
                .iter()
                .filter(|d| !d.receiver)
                .map(|d| {
                    serde_json::json!({
                        "name": d.name, "kind": "mouse", "vid": d.vid, "pid": d.pid,
                        "usage_page": d.usage_page, "usage": d.usage,
                    })
                }),
        );
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_logitech::Logitech::default());
}
