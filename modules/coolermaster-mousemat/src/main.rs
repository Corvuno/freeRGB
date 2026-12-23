// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_mousemat::table::{USAGE, USAGE_PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // Same on every OS: the detector matches any interface on usage page 0xFF00, so no interface is listed.
        let rows = [
            ("Cooler Master MP750 Medium", 0x0105u16),
            ("Cooler Master MP750 Large", 0x0107),
            ("Cooler Master MP750 XL", 0x0109),
        ];
        let devices: Vec<_> = rows
            .iter()
            .map(|(name, pid)| {
                serde_json::json!({"name": name, "kind": "mousemat", "vid": VID, "pid": pid, "usage_page": USAGE_PAGE, "usage": USAGE})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(
        freergb_module_coolermaster_mousemat::CoolerMasterMousemat::default(),
    );
}
