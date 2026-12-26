// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_steelseries::{devices_table::DETECTORS, table::proto_of_handler};
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        println!("{}",serde_json::to_string_pretty(&DETECTORS.iter().filter(|d| proto_of_handler(d.handler).is_some()).map(|d|serde_json::json!({"name":d.name,"vid":d.vid,"pid":d.pid,"kind":"accessory"})).collect::<Vec<_>>()).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_steelseries::SteelSeries::default());
}
