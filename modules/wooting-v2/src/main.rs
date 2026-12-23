// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_wooting_v2::devices_table::BASES;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // One entry per USB PID: base, base|1 (DINP) and base|2 (NONE), all on usage page 0x1337.
        let devices: Vec<_> = BASES
            .iter()
            .flat_map(|(base, name)| (0..3u16).map(move |k| (base | k, *name)))
            .map(|(pid, name)| serde_json::json!({"name": name, "kind": "keyboard", "vid": 0x31E3, "pid": pid, "interface": 0, "usage_page": 0x1337}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_wooting_v2::WootingV2::default());
}
