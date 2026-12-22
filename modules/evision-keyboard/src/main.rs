// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::InterfaceInfo;
use freergb_module_evision_keyboard::devices_table::DETECTORS;
use freergb_module_evision_keyboard::table;

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // Only rows the module accepts: the release workflow copies this list
        // into the module catalog.
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter(|d| {
                table::identify(&InterfaceInfo {
                    vid: d.vid,
                    pid: d.pid,
                    interface: i32::from(d.interface),
                    usage_page: d.usage_page,
                    usage: 0,
                    product: None,
                })
                .supported
            })
            .map(|d| {
                let mut device = serde_json::json!({
                    "name": d.name, "kind": "keyboard", "vid": d.vid, "pid": d.pid,
                });
                device["interface"] = d.interface.into();
                device["usage_page"] = d.usage_page.into();
                device
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_evision_keyboard::EVision::default());
}
