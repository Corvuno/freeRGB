// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_mouse::table::{INTERFACE, USAGE, USAGE_PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // One row per detector. Same on every OS: upstream registers interface 1 for all three.
        let rows = [
            ("Cooler Master MM530", 0x0065u16),
            ("Cooler Master MM720", 0x0141),
            ("Cooler Master MM730", 0x0165),
            ("Cooler Master MM711", 0x0101),
        ];
        let devices: Vec<_> = rows
            .iter()
            .map(|(name, pid)| {
                serde_json::json!({"name": name, "kind": "mouse", "vid": VID, "pid": pid, "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(freergb_module_coolermaster_mouse::CoolerMasterMouse::default());
}
