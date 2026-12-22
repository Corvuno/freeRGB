# Provenance: freeRGB module `hyperx-alloy-origins-core`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/HyperXKeyboardController/HyperXAlloyOriginsCoreController`
(`HyperXAlloyOriginsCoreController.cpp`, `...ControllerDetect.cpp`, `RGBController_HyperXAlloyOriginsCore.cpp`), plus
`KeyboardLayoutManager/KeyboardLayoutManager.cpp` for the key count and value assignment.

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| `REGISTER_HID_DETECTOR_I` rows (0951:16E6, 03F0:098F), interface 2 | `devices_table.rs`, `table::identify` | 2 devices |
| `GetVariant` (write `0x10`, read byte 56) | `report::variant_request`, `lib.rs::initialize` | variant 0x10 (ABNT2) is refused; every other value uses the ANSI layout, as upstream does |
| `hyperx_core_default_values` (89 values) | `devices_table::KEY_VALUES` | LED i has value `KEY_VALUES[i]`. KEYBOARD_SIZE_TKL = 63 main + 13 fn row + 13 extras = 89 keys, so the assignment is exact |
| `SetLEDsDirect` (offset formula, G/R/B planes 16 bytes apart) | `report::color_buffer` | 380-byte buffer |
| `SendRGBToDevice` (`0xA2`, sequence, 60-byte payloads, `hid_write` of len+5) | `report::chunks` | 7 writes per frame for the full buffer |

Not ported: `SetBrightness` (report `0xA7`), the ABNT2 regional overlay, the keepalive thread.
Upstream sends the colour buffer from the keepalive thread; this module sends it inside `frame`.

Test status: simulated only. Expected bytes in `src/tests.rs` come from the upstream formulas (for example value 48 goes to
offset 192 and value 7 to offset 9). Nothing was tested on hardware.
