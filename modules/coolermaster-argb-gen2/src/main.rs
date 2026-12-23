// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_argb_gen2 as gen2;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = gen2::DEVICES
            .iter()
            .map(|&(pid, name, _)| serde_json::json!({"name": name, "kind": "lighting_controller", "vid": gen2::VID, "pid": pid, "usage_page": 0xff01, "usage": 1}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(gen2::Gen2::default());
}
