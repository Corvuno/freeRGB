// SPDX-License-Identifier: GPL-2.0-or-later
//! Module executable; `--list-devices` prints the catalog device matches.
use freergb_module_api::InterfaceInfo;
use freergb_module_razer_chroma::devices_table::DETECTORS;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter_map(|d| {
                let (device, _) = freergb_module_razer_keyboard::identify(&InterfaceInfo {
                    vid: d.vid,
                    pid: d.pid,
                    interface: d.interface.unwrap_or(0),
                    usage_page: d.usage_page.unwrap_or(0),
                    usage: d.usage.unwrap_or(0),
                    product: None,
                });
                device.map(|device| {
                    serde_json::json!({
                        "name": d.name, "kind": device.kind,
                        "vid": d.vid, "pid": d.pid, "interface": d.interface,
                        "usage_page": d.usage_page, "usage": d.usage,
                    })
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_razer_keyboard::RazerKeyboard::default());
}
