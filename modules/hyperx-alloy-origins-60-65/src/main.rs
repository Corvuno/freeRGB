// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_hyperx_alloy_origins_60_65::devices_table::DETECTORS;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // The release catalog needs the same list from every target, so it names no
        // interface (that differs per OS); `identify` refuses the wrong one.
        let devices: Vec<_> = DETECTORS
            .iter()
            .map(|d| serde_json::json!({"name": d.name, "kind": "keyboard", "vid": d.vid, "pid": d.pid}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(
        freergb_module_hyperx_alloy_origins_60_65::HyperXAlloyOrigins60and65::default(),
    );
}
