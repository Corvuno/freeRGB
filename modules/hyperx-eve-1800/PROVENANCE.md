# Provenance: freeRGB module `hyperx-eve-1800`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/HyperXKeyboardController/HyperXEve1800Controller`
(`HyperXEve1800Controller.cpp`, `...ControllerDetect.cpp`, `RGBController_HyperXEve1800.cpp`).

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| `REGISTER_HID_DETECTOR_I` (03F0:08C2, interface 2) | `devices_table.rs`, `table.rs` | one row, no usage filter |
| `HYPERX_EVE_1800_ZONE_COUNT` = 10 | `report::LED_COUNT` | 10 keys |
| `SendDirectInitialization` (`0x44 0x01 0x04 0x00`) | `report::init` | `hid_write`, before each frame |
| `SendDirectColorPacket` (`0x44 0x02 0x00 0x00`, RGB per key from byte 4) | `report::color_packet` | one packet with all 10 colours |

Not ported: brightness packet (`0x40 0x01`), keepalive thread (upstream resends colours every 50 ms; the daemon resends each tick).
Test status: simulated only. Nothing was tested on hardware.
