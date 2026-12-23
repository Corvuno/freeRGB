// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let devices: Vec<_> = freergb_module_asus_aura_usb::devices_table::DETECTORS
            .iter()
            .filter_map(|d| {
                // The keyboards' interface is checked by `identify` (1, or 2
                // for the K1 and K5); the catalog lists ids only, the same on
                // every system.
                [1, 2].into_iter().find_map(|interface| {
                    let id = freergb_module_asus_aura_usb::table::identify(
                        &freergb_module_api::InterfaceInfo {
                            vid: d.vid,
                            pid: d.pid,
                            interface,
                            usage_page: 0xff00,
                            usage: 1,
                            product: None,
                        },
                    );
                    id.supported.then(|| {
                        serde_json::json!({"name": d.name, "kind": id.kind, "vid": d.vid, "pid": d.pid})
                    })
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(devices));
        return;
    }
    freergb_module_api::sdk::run(freergb_module_asus_aura_usb::AsusAuraUsb::default());
}
