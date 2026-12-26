// SPDX-License-Identifier: GPL-2.0-or-later
//! Module executable; `--list-devices` prints the catalog device matches.
use freergb_module_qmk_keyboard::{list_devices, QmkKeyboard};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        println!("{}", serde_json::Value::Array(list_devices()));
        return;
    }
    freergb_module_api::sdk::run(QmkKeyboard::default());
}
