// SPDX-License-Identifier: GPL-2.0-or-later
use freergb_module_coolermaster_argb_monitor::table::{self, INTERFACE, USAGE, USAGE_PAGE, VID};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        // Same on every OS: interface 0 for both monitors, as upstream registers.
        let devices: Vec<_> = table::PIDS
            .iter()
            .map(|&pid| {
                serde_json::json!({"name": table::model(pid).unwrap_or_default(), "kind": "other", "vid": VID, "pid": pid, "interface": INTERFACE, "usage_page": USAGE_PAGE, "usage": USAGE})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&devices).unwrap());
        return;
    }
    freergb_module_api::sdk::run(
        freergb_module_coolermaster_argb_monitor::CoolerMasterArgbMonitor::default(),
    );
}
