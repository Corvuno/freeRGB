# Provenance: freeRGB module `qmk-keyboard`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/QMKController`
(`QMKVialRGBController.cpp/.h`, `RGBController_QMKVialRGB.cpp`,
`QMKVialRGBControllerDetect.cpp`, `QMKKeychronController.cpp/.h`,
`RGBController_QMKKeychron.cpp`, `QMKKeychronController_Devices.cpp/.h`,
`QMKKeychronControllerDetect.cpp`, `QMKKeycodes.cpp`). Upstream's Vial code names
Raspberry Pi's `rpi-keyboard-config` as a source. No SignalRGB code is used.

`src/hsv.rs` ports `rgb2hsv` from OpenRGB's `qt/hsv.cpp`, Copyright (c) 2013
Martin Mitas, MIT licence; the full notice is in that file.

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| Detectors | `src/lib.rs::identify` | Usage page 0xFF60, usage 0x61. VialRGB: 0x2E8A:0x0011 Raspberry Pi 500+, 0x20A0:0x422D YMDK 84. Keychron: 0x3434 with the 426 product ids of the device list |
| `QMKVialRGBController` constructor | `src/vial.rs::open` | VIA version at least 9, Vial at least 4 with the VialRGB flag; effects, LED count, place and keycode of each LED |
| `CmdSetMode`, `CmdSendLEDs` | `src/vial.rs::direct`, `show` | `07 41` with effect 1 (Direct), `07 42` with nine colours |
| `QMKKeychronController` constructor | `src/keychron.rs::open` | Firmware, features, RGB version, LED count, LED numbers by row, keycodes, matrix corrections |
| `CmdSetRGBMatrixMode`, `CmdSetPerKeyRGBType`, `CmdSendLEDs` | `src/keychron.rs::direct`, `show` | `07 03 02 17`, `A8 08 00`, `A8 0A` with nine colours |
| `qmk_keynames`, `keychron_patches` | `src/tables.rs` (generated) | Key names, models, matrix corrections |

`tests/data/upstream.txt` holds the reports of the original C++ code, compiled
and recorded by `scripts/openrgb/record-upstream.mjs`; the tests compare every
byte. The same script generates `src/tables.rs` from the running code.
The names of the Keychron models come from comments in upstream's list; where one
is missing, the name of the constant is used.

Differences from upstream:
- Keychron: only the listed models, not every product of the vendor. That leaves
  out the wireless receivers, and with them the queries `B2` and `B3`.
- Queries whose answer is only displayed are left out (`01` and `A0` for Keychron,
  `08 40` for Vial).
- A Vial keyboard has to list the Direct effect.
- The Vial keycode is read in its real byte order; upstream reads one byte of it
  and gets the same names only for plain keys.
- LEDs without a key get a number as name and a place below the keys.
- Upstream sends leftovers from its stack behind the last Vial colour; here zeros.
- Not in this module: the commands that save (`08`/`09` of VIA's custom values,
  `A8 02`), effect modes, and the older QMK OpenRGB protocol, which upstream only
  uses for keyboards that a user enters by hand.

Test status: simulated only, no hardware confirmed.

<!-- BEGIN GENERATED PROVENANCE (scripts/fill-module-provenance.py) -->

## Upstream attribution (generated)

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`.
Licence of the used files: GPL-2.0-or-later (SPDX column below is read from each header; where a header says otherwise the module licence needs a manual check).
Scope: files named in the hand-written record.

| Upstream file | URL at commit | SPDX | Copyright / author lines in header |
|---|---|---|---|
| `Controllers/QMKController/QMKVialRGBController/QMKVialRGBController.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKVialRGBController/QMKVialRGBController.cpp) | GPL-2.0-or-later | Adam Honse <calcprogrammer1@gmail.com) 29 Sep 2025 |
| `Controllers/QMKController/QMKVialRGBController/QMKVialRGBController.h` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKVialRGBController/QMKVialRGBController.h) | GPL-2.0-or-later | Adam Honse <calcprogrammer1@gmail.com) 29 Sep 2025 |
| `Controllers/QMKController/QMKVialRGBController/RGBController_QMKVialRGB.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKVialRGBController/RGBController_QMKVialRGB.cpp) | GPL-2.0-or-later | Adam Honse <calcprogrammer1@gmail.com) 29 Sep 2025 |
| `Controllers/QMKController/QMKVialRGBController/QMKVialRGBControllerDetect.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKVialRGBController/QMKVialRGBControllerDetect.cpp) | GPL-2.0-or-later | Adam Honse <calcprogrammer1@gmail.com> 29 Sep 2025 |
| `Controllers/QMKController/QMKKeychronController/QMKKeychronController.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/QMKKeychronController.cpp) | GPL-2.0-or-later | Amadej Kastelic 21 Jun 2026; Adam Honse <calcprogrammer1@gmail.com> 22 Jun 2026 |
| `Controllers/QMKController/QMKKeychronController/QMKKeychronController.h` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/QMKKeychronController.h) | GPL-2.0-or-later | Amadej Kastelic 21 Jun 2026; Adam Honse <calcprogrammer1@gmail.com> 22 Jun 2026 |
| `Controllers/QMKController/QMKKeychronController/RGBController_QMKKeychron.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/RGBController_QMKKeychron.cpp) | GPL-2.0-or-later | Amadej Kastelic 21 Jun 2026; Adam Honse <calcprogrammer1@gmail.com> 22 Jun 2026 |
| `Controllers/QMKController/QMKKeychronController/QMKKeychronController_Devices.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/QMKKeychronController_Devices.cpp) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/QMKController/QMKKeychronController/QMKKeychronController_Devices.h` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/QMKKeychronController_Devices.h) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/QMKController/QMKKeychronController/QMKKeychronControllerDetect.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeychronController/QMKKeychronControllerDetect.cpp) | GPL-2.0-or-later | Amadej Kastelic 21 Jun 2026; Adam Honse <calcprogrammer1@gmail.com> 22 Jun 2026 |
| `Controllers/QMKController/QMKKeycodes.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/QMKController/QMKKeycodes.cpp) | GPL-2.0-or-later | Adam Honse <calcprogrammer1@gmail.com) 07 Oct 2025 |
| `qt/hsv.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/qt/hsv.cpp) | no SPDX line in header | Copyright (c) 2013 Martin Mitas; the rights to use, copy, modify, merge, publish, distribute, sublicense,; The above copyright notice and this permission notice shall be included in; THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER; define MIN3(a,b,c) MIN((a), MIN((b), (c)) |

Changes: ported to a Rust freeRGB module (process module under `modules/qmk-keyboard/`); behaviour changes are listed in the hand-written sections above.

Generated by mechanical header extraction; not a legal review.
<!-- END GENERATED PROVENANCE -->
