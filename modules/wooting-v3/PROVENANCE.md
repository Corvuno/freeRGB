# Provenance: freeRGB module `wooting-v3`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/WootingKeyboardController`
(`WootingKeyboardControllerDetect.cpp`, `WootingV3KeyboardController/WootingV3KeyboardController.cpp`,
`WootingKeyboardController.cpp` for `SendInitialize`, `RGBController_WootingKeyboard.cpp`).

## Constructor and init calls, compared

| Upstream call | Module | Result |
|---|---|---|
| `WootingV3KeyboardController` constructor -> `SendInitialize()` | `initialize` | same as V2: feature report `[00 D0 DA 33 00 00 00 00]`, then 50 ms. Equal. |
| `SendDirect`: `hid_write` of 2046 bytes, header `04 D1 DA 0B` | `report::frame` | one 2046-byte write per frame. Differs from V2 (257 bytes, `00 D0 DA 0B`). |
| R5G6B5 per slot at `4 + 2*i`, little-endian, `RGB32ToRGBcolor16` | `report::rgb565`, `report::frame` | same as V2 |
| Detection: usage page `0xFF55` (`WOOTING_CONFIG_USAGE_PAGE_V3`), VID `31E3` | `table::identify` | 11 base PIDs x 3 USB PIDs; page `0x1337` refused |

## Detection and layouts

- `REGISTER_WOOTING_DETECTOR` for the same 11 base PIDs as V2 (`devices_table.rs`, `table.rs`).
- Layouts, `matrix_table.rs`, the same five matrices as V2, from `scripts/openrgb/extract-wooting-v2.mjs`
  (`RGBController_WootingKeyboard.cpp`, shared by all variants).

Not ported: V1 (legacy VID `03EB`, CRC16, multi-part buffers), keepalive and brightness.
Device split: a device with page `0xFF55` is V3 only. V2 (page `0x1337`) refuses it.
Test status: simulated only. Nothing was tested on hardware.
