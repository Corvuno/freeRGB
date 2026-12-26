// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = freergb_module_roccat_vulcan::devices::DEVICES
            .iter()
            .map(|d| {
                serde_json::json!({
                    "name": d.name,
                    "kind": "keyboard",
                    "vid": d.vid,
                    "pid": d.pid,
                    "interface": freergb_module_roccat_vulcan::devices::CONTROL_INTERFACE,
                    "usage_page": d.control_page,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_roccat_vulcan::RoccatVulcan::default());
}
