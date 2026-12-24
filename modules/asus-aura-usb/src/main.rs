// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        let devices: Vec<_> = freergb_module_asus_aura_usb::devices_table::DETECTORS
            .iter()
            .filter_map(|d| {
                // `identify` checks the interface; the catalog lists ids only,
                // the same on every system. These are the interfaces and usages
                // upstream registers for the ported controllers.
                [
                    (1, 0xff00, 1),
                    (2, 0xff00, 1),
                    (2, 0xff31, 0x76),
                    (0, 0xff72, 0xa1),
                    (0, 0x00ff, 1),
                    (1, 0x0008, 1),
                ]
                .into_iter()
                .find_map(|(interface, usage_page, usage)| {
                    let id = freergb_module_asus_aura_usb::table::identify(
                        &freergb_module_api::InterfaceInfo {
                            vid: d.vid,
                            pid: d.pid,
                            interface,
                            usage_page,
                            usage,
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
