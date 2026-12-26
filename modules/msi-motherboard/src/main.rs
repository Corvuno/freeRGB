// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_msi_motherboard::{devices_table::DETECTORS, table, MsiMotherboard};
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let out: Vec<_> = DETECTORS.iter().filter(|d| table::locked(d).is_none()).map(|d| serde_json::json!({"name": d.name, "vid": d.vid, "pid": d.pid, "usage_page": d.usage_page, "usage": d.usage, "kind": "lighting_controller"})).collect();
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return;
    }
    freergb_module_api::sdk::run(MsiMotherboard::default());
}
