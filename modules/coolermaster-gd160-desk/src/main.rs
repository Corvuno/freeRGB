// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_gd160_desk::table::{INTERFACE, PID, USAGE, USAGE_PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // Same on every OS: interface 0, as upstream registers.
        let devices = serde_json::json!([{"name": "Cooler Master GD160 ARGB Gaming Desk", "kind": "other", "vid": VID, "pid": PID, "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE}]);
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(
        freergb_module_coolermaster_gd160_desk::CoolerMasterGd160::default(),
    );
}
