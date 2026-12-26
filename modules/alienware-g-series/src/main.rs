// SPDX-License-Identifier: GPL-2.0-or-later
//! Module executable: speaks the freeRGB module protocol on stdin/stdout.
//! `--list-devices` prints the supported device matches for the catalog.
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        println!("{}", freergb_module_alienware_g_series::device_list());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_alienware_g_series::Device::default());
}
