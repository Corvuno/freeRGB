// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_asus_aura_core::{devices_table::DETECTORS, table, AsusAuraCore};

fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // 0x1866 has a row for either controller; the catalog needs it once.
        let mut pids = std::collections::BTreeSet::new();
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter(|d| pids.insert(d.pid))
            .map(|d| {
                serde_json::json!({
                    "name": d.name,
                    "kind": "laptop",
                    "vid": d.vid,
                    "pid": d.pid,
                    "usage_page": table::USAGE_PAGE,
                    "usage": table::USAGE,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(AsusAuraCore::default());
}
