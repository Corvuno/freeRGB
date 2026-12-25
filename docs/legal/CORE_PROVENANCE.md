# Origin of code in the MIT/Apache core

Checked 2026-12-23 on `main` at `5d7e959`. Engineering evidence, not a legal
opinion; whether a use of protocol knowledge is a derivative work is question 7
in [LICENSE_ASSESSMENT.md](LICENSE_ASSESSMENT.md) and stays open for a lawyer.

## Method and limits

- All tracked source files in `crates/`, `effects/`, `providers/`, `appwrite/`,
  `apps/`, `website/` and `scripts/` were compared by script with every C/C++
  file of OpenRGB `bbc77470a7cba56af60989e54ba910d5ac66a3ac` (outside
  `dependencies/`): identical string literals, distinctive identifiers, comment
  passages of seven words, and number sequences of 16 values.
- Result for `crates/`, `effects/` and `providers/`: no shared number table and no
  shared comment passage except URLs of the public LIFX documentation and a
  description of a serial setting ("8 data bits, no parity, one stop"). Shared
  strings and identifiers are generic words, operating-system names and packet
  names of the OpenRGB network protocol (`DEVICE_LIST_UPDATED`).
- `asrock_polychrome.rs` and `gigabyte_fusion2.rs` were also read side by side with
  the upstream controllers.
- A script cannot find a close paraphrase in another language. SignalRGB,
  FanControl and OpenLinkHub sources were not available for comparison.

## Per file

| Code | Stated source | Finding | Open |
|---|---|---|---|
| `freergb-protocols/src/gigabyte_fusion2.rs` | OpenRGB source (GPL-2.0-or-later; `GigabyteFusion2USB_Devices.h` is GPL-2.0-only) | Own structure: calibration check, restore, error handling. Same command bytes, report offsets and LED length classes, which the device dictates. | Written after reading GPL source: lawyer question 7 |
| `freergb-protocols/src/asrock_polychrome.rs` | OpenRGB source (GPL-2.0-or-later) | Own structure; upstream has no restore. Same command bytes, zone order and packet sizes; similar zone names. | as above |
| `freergb-protocols/src/asus_aura.rs` | OpenRGB source (GPL-2.0-or-later); for the effect channel commands `ec 31` and `ec b1` [merge request 3971](https://gitlab.com/CalcProgrammer1/OpenRGB/-/merge_requests/3971) | Script comparison only: no shared text or table. The part from merge request 3971 was added after that comparison: same command bytes, order and 50 ms wait. | as above |
| `freergb-protocols/src/registry.rs` | OpenRGB list of USB ids | Eleven motherboard controller ids and one id range | as above, low |
| `freergb-protocols/src/corsair_bragi/` and `devices/corsair/k70-core.toml` | SignalRGB plugins, read as JavaScript; logs and queries on the owner's hardware; OpenLinkHub database (GPL-3.0) for LED counts | Written in own words according to [REVERSE_ENGINEERING.md](../REVERSE_ENGINEERING.md). Key numbers are USB HID usage ids except for modifiers and Fn. | SignalRGB's plugins carry no licence, and its terms of use were not reviewed |
| `freergb-openrgb/` | Published OpenRGB SDK protocol description | No shared text or table; own client and server | - |
| `freergb-net/` (WLED, DDP, E1.31, LIFX, Yeelight) | Public vendor and protocol documentation, linked in each file | No shared text or table with OpenRGB | - |
| `freergb-daemon/src/hwmon.rs`, `freergb-control/` | Linux hwmon documentation; LibreHardwareMonitor behaviour (MPL-2.0) for test models | No driver code: uses the kernel's sysfs interface | - |
| `freergb-daemon/src/fancontrol_import.rs` | Configuration files written by FanControl | Reads the file format, no FanControl code | - |
| `freergb-gpu-adlx/`, `freergb-gpu-nvml/` | Public AMD (MIT) and NVIDIA interfaces | Loads the installed driver library, bundles nothing | - |
| `effects/` | Own | No match with OpenRGB | - |

The three motherboard adapters were labelled "independently implemented". The
source comments now say how they came about instead.

## Way out if a lawyer objects

GPL modules for the ASUS and Gigabyte controllers already exist
(`modules/asus-aura-usb`, `modules/gigabyte-rgbfusion2`). The core adapters can be
removed in favour of modules, and ASRock support can be moved into one. That
removes the question for OpenRGB-based knowledge without losing the devices.

## Scripts

`scripts/openrgb/port-*.mjs` and `extract-*.mjs` read OpenRGB files and write
module tables. They contain names of OpenRGB symbols and write a GPL header into
the generated files. They are part of the module source archives and are not
installed with the application.
