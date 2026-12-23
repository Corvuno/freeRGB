// SPDX-License-Identifier: GPL-2.0-or-later
//! Module executable: speaks the freeRGB module protocol on stdin/stdout.
//! `--list-devices` prints the supported device matches for the catalog.
use freergb_module_lenovo::devices_table::DETECTORS;
use freergb_module_lenovo::table;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let devices: Vec<_> = DETECTORS
            .iter()
            .filter_map(|d| {
                // `identify` checks the interface; the catalog lists ids only.
                let id = table::identify(&table::catalog_interface(d));
                id.supported.then(|| {
                    serde_json::json!({
                        "name": d.name, "kind": id.kind.unwrap(),
                        "vid": d.vid, "pid": d.pid,
                    })
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_lenovo::Lenovo::default());
}
