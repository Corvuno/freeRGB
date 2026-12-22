// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_api::InterfaceInfo;
use freergb_module_roccat_kone_pro_air::devices_table::DETECTORS;
use freergb_module_roccat_kone_pro_air::table;

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // Only rows the module accepts: the release workflow copies this list
        // into the module catalog.
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter_map(|d| {
                let id = table::identify(&InterfaceInfo {
                    vid: d.vid,
                    pid: d.pid,
                    interface: i32::from(d.interface),
                    usage_page: d.usage_page,
                    usage: d.usage,
                    product: None,
                });
                let kind = id.kind.filter(|_| id.supported)?;
                Some(serde_json::json!({
                    "name": d.name,
                    "kind": kind,
                    "vid": d.vid,
                    "pid": d.pid,
                    "interface": d.interface,
                    "usage_page": d.usage_page,
                    "usage": d.usage,
                }))
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_roccat_kone_pro_air::K::default());
}
