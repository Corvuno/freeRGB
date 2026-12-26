// SPDX-License-Identifier: GPL-2.0-or-later
//! Module executable: speaks the freeRGB module protocol on stdin/stdout.
//! `--list-devices` prints the supported device matches for the catalog.
use freergb_module_alienware_keyboard::table;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = table::DETECTORS
            .iter()
            .map(|d| {
                serde_json::json!({
                    "name": d.name, "kind": table::kind(d.pid), "vid": d.vid, "pid": d.pid,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_alienware_keyboard::A::default());
}
