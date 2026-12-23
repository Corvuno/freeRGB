// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_keyboard_v1::table::{INTERFACE, USAGE, USAGE_PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // Same on every OS: interface 1 for all three, as upstream registers.
        let rows = [
            ("Cooler Master MasterKeys Pro S", 0x003Cu16),
            ("Cooler Master MasterKeys Pro L", 0x003B),
            ("Cooler Master MasterKeys Pro L White", 0x0047),
        ];
        let devices: Vec<_> = rows
            .iter()
            .map(|(name, pid)| {
                serde_json::json!({"name": name, "kind": "keyboard", "vid": VID, "pid": pid, "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(
        freergb_module_coolermaster_keyboard_v1::CoolerMasterKeyboardV1::default(),
    );
}
