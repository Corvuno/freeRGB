// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let devices: Vec<_> = freergb_module_redsquare_keyrox::DETECTORS
            .iter()
            .map(|d| {
                serde_json::json!({
                    "name": d.name, "kind": freergb_module_redsquare_keyrox::KIND,
                    "vid": d.vid, "pid": d.pid,
                    "interface": d.interface, "usage_page": d.usage_page, "usage": d.usage,
                })
            })
            .collect();
        println!("{}", serde_json::json!(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_redsquare_keyrox::RedsquareKeyrox::default());
}
