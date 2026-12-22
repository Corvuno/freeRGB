# Provenance: freeRGB module `hyperx-alloy-origins`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/HyperXKeyboardController/HyperXAlloyOriginsController`
(`HyperXAlloyOriginsController.cpp`, `...ControllerDetect.cpp`, `RGBController_HyperXAlloyOrigins.cpp`).

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| `REGISTER_HID_DETECTOR_I` / `_IP` rows (0951:16E5, 03F0:0591), interfaces 3 and 0, HP row with usage page 0xFF90 | `devices_table.rs`, `table.rs` | 4 rows |
| `SendDirectInitialization` (`0x04`, `0xF2`, byte 9 = `0x09`) | `report::init` | sent before each frame |
| `skip_idx` (19 values) inserted as black colours | `report::expand` | 107 LEDs become 126 entries |
| `SendDirectColorPacket` (`0x81` marker, RGB, 16 per packet) | `report::color_packet` | empty slot sends one black colour |
| 9 packets per frame | `report::frame` | identical packet count and contents |

Not ported: keepalive thread (upstream resends colours every 50 ms), brightness, key-matrix overlays.
Test status: simulated only. Expected offsets in `src/tests.rs` come from the upstream loop (for example output 22 → bytes 25..=28 of packet 1).
Nothing was tested on hardware.
