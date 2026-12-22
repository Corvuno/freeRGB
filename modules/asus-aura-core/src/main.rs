// SPDX-License-Identifier: GPL-2.0-or-later
fn main() {
    if std::env::args().any(|a| a == "--list-devices") {
        // No protocol path is ported, so no device is offered to the catalog.
        // The module still answers `identify` with the reason.
        println!("[]");
        return;
    }
    freergb_module_api::sdk::run(freergb_module_asus_aura_core::AsusAuraUsb::default());
}
