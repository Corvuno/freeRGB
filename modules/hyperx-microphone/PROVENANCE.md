# Provenance: freeRGB module `hyperx-microphone`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/HyperXMicrophoneController`
(`HyperXMicrophoneController.cpp`, `HyperXMicrophoneControllerDetect.cpp`, `RGBController_HyperXMicrophone.cpp`).

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| `REGISTER_HID_WRAPPED_DETECTOR_I` rows (7 Quadcast S, 1 DuoCast) | `devices_table.rs`, `table::identify` | VID 0x0951 / 0x03F0, PIDs 0x171F, 0x0F8B, 0x068C, 0x0294, 0x028C, 0x048C, 0x0D8B, 0x098C, interface 0, no usage filter |
| `SendDirect` (top at byte 2, bottom at byte 6, marker 0x81 at bytes 1 and 5) | `report::direct` | 65-byte feature report via `send_feature`; 2 colours required |
| `SendToRegister(0xF2, 0, 1)` (apply step) | `report::apply` | sent after each direct frame |

Not ported: `SaveColors` (register 0x53, writes the device's memory), `SendEOT`, effect modes,
the keepalive thread and the mutex around sends. The module only sends temporary colour data.

Test status: simulated only. Bytes in `src/tests.rs` are written out from the upstream code,
not taken from the Rust output. Nothing was tested on hardware.
