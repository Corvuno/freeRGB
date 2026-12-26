// SPDX-License-Identifier: GPL-2.0-only
//! Module executable; `--list-devices` prints the catalog device matches.
use freergb_module_mountain_everest60::{list_devices, Everest60};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        println!("{}", serde_json::Value::Array(list_devices()));
        return;
    }
    freergb_module_api::sdk::run(Everest60::default());
}
