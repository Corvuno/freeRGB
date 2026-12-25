# Provenance

Ported from OpenRGB commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`,
`Controllers/MSIMotherboardController/`. The detector inventory is generated
by `scripts/openrgb/port-msi-devices.mjs` from
`MSIMotherboardControllerDetect.cpp`.

The freeRGB port uses brokered HID reports and never sees a device path.

The board table and the detectors come from `scripts/openrgb/port-msi-devices.mjs`.
`tests/data/upstream.txt` holds the reports OpenRGB's own classes send for every
supported board; `scripts/openrgb/record-msi-motherboard.mjs` compiles them
against a recording HID stub and writes the file.

## Why the family is dangerous, and what protects the board

OpenRGB once damaged lighting controllers with this code (issue 389) and switched
it off (commit `ac2d9115`). The record for the Corsair header was one byte short
(fixed in `495c3cfe`), so the settings block was one byte too short and everything
behind that record, including the save flag, was shifted. OpenRGB names no cause;
that this was it is our conclusion from the commits.

- The 0x52 report is read first. Its length has to be the one known for the
  product ID (112, 162 or 185 bytes; one more is tolerated as upstream does).
  Unlike OpenRGB, no board is driven with guessed defaults.
- Report ID, save flag, and mode and brightness of every zone used are checked.
  Anything unexpected ends the start before the first output or feature report.
- 112-byte, 162-byte and zone based 185-byte boards: the settings block sent for
  colours is the block read from the board. Only the records of the driven zones
  and the onboard master record change. It is sent only when it differs from the
  last one the board accepted.
- 185-byte boards with per-LED colours: the first frame sends upstream's constant
  `ENABLE_PER_LED` block. It replaces all lighting settings of the board, not only
  colours, until the read settings are sent back.
- The save flag is always 0. Nothing in the module can set it.
- On shutdown the settings read at the start are sent back, also with save flag 0.
  If freeRGB is killed, the last colours stay until power is lost.

## Ported sub-controllers

| Family | Boards | Upstream path | freeRGB |
|---|---|---|---|
| 112 bytes | 1 (MS-7B16, the only board commit `c1dc0fdf` added it for) | `SetMode(STATIC)`, `SetZoneColor()`, `Update(false)` | byte-exact |
| 162 bytes | 8, all of `board_configs` | same | byte-exact |
| 185 bytes, per LED | 78, and 5 more behind the common ID | `SelectPerLedProtocol()` and `Update()`, synchronized mode | byte-exact: one constant 185-byte block, then one 725-byte report 0x53 per frame |
| 185 bytes, zone based | 6, and 1 more behind the common ID | `SetLedColor()`, `Update()` | colour records as upstream; all other bytes as read from the board |

Boards with the common ID `0db0:0076` carry their product ID in the first four
characters of the serial number. The signed probe policy (`probe-policy.json`)
permits reading it; it is not stored or logged. An unknown product ID is refused.

Upstream files: `MSIMotherboardControllerDetect.cpp`, `MSIMotherboardCommon.h`,
`MSIMotherboard112Controller.cpp`, `MSIMotherboard162Controller.cpp`,
`MSIMotherboard185Controller.cpp`, `RGBController_MSIMotherboard112.cpp`,
`RGBController_MSIMotherboard162.cpp`, `RGBController_MSIMotherboard185.cpp`.

OpenRGB's per-LED mode is based on [mystic-why](https://github.com/garashchenko/mystic-why)
(ISC License, Copyright (c) 2020, Aleksandr Garashchenko). Its notice:

> Permission to use, copy, modify, and/or distribute this software for any purpose
> with or without fee is hereby granted, provided that the above copyright notice
> and this permission notice appear in all copies.
>
> THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD
> TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN
> NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL
> DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER
> IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN
> CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

## Differences from upstream

- 112 bytes: upstream's Direct mode sends a block built from constants. The module
  uses upstream's Static path instead, which changes the block read from the board.
  The seventh onboard LED is not listed, because the block has no record for it.
- 185 bytes, zone based: upstream sends a block built from constants, which also
  resets the LED counts of the ARGB headers. They stay as read. The Corsair header
  is not driven: upstream writes colour values over its fan count there.
- 185 bytes, per LED: ARGB headers have a fixed size of 40 LEDs (JRAINBOW1 and 2)
  and 120 LEDs (JRAINBOW3, JCORSAIR). Longer strips need upstream's other mode with
  several reports per frame, which is not ported.
- PRO H610M-G DDR4 (MS-7D46): upstream gives JRGB1 and the first JRAINBOW1 LED the
  same slot, so JRGB1 shows the colour of that LED. Kept as upstream.
- Hardware effects and saving to flash are left out.
- Shutdown restores the settings; upstream leaves the last colours.

## Locked detector rows (17 of 111)

| Boards | Reason |
|---|---|
| MS-7C59, 7C76, 7C83, 7C86 | OpenRGB switches direct colours off (`DIRECT_MODE_DISABLED`) |
| MS-7D88 | OpenRGB's `Update()` sends nothing for this board in Direct |
| MS-7D04 | no board configuration, so the zones are unknown |
| MS-7E20, 7E32, 7E34, 7E59, 7E66, 7E70, 7E76, 7E80, 7E81, 7E86 and the X870 row (usage page 0xFF00) | 761-byte protocol. Its setup block is marked "Copying from signal plugin", and the SignalRGB plugins have no licence, so it is not ported |

Thirteen further rows are compiled out upstream (`ENABLE_UNTESTED_MYSTIC_LIGHT`,
"bricking risk"). Versions before 0.2.0 listed them by mistake; they are gone.

## Test status

Simulated, not confirmed on hardware. All 99 boards (93 with their own product ID
and 6 more that only exist behind the common ID) are compared with the recorded
reports.

## Fixes in 0.2.0

- 162 bytes: old brightness bits were mixed into the new value, the onboard master
  kept old sync bits, and MS-7B85 had 10 instead of 7 onboard LEDs.
- The firmware version was read without waiting; an empty answer crashed the module.
- 0.1.0 already fixed the detector identifiers (usage page `0x0001`, usage `0x00`).

<!-- BEGIN GENERATED PROVENANCE (scripts/fill-module-provenance.py) -->

## Upstream attribution (generated)

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`.
Licence of the used files: GPL-2.0-or-later (SPDX column below is read from each header; where a header says otherwise the module licence needs a manual check).
Scope: files named in the hand-written record.

| Upstream file | URL at commit | SPDX | Copyright / author lines in header |
|---|---|---|---|
| `Controllers/MSIMotherboardController/MSIMotherboardControllerDetect.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboardControllerDetect.cpp) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/MSIMotherboardController/MSIMotherboardCommon.h` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboardCommon.h) | GPL-2.0-or-later | Adam Honse 06 Mar 2021 |
| `Controllers/MSIMotherboardController/MSIMotherboard112Controller/MSIMotherboard112Controller.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard112Controller/MSIMotherboard112Controller.cpp) | GPL-2.0-or-later | thombo 17 Dec 2022 |
| `Controllers/MSIMotherboardController/MSIMotherboard162Controller/MSIMotherboard162Controller.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard162Controller/MSIMotherboard162Controller.cpp) | GPL-2.0-or-later | T-bond 03 Apr 2020; Adam Honse 06 Mar 2021 |
| `Controllers/MSIMotherboardController/MSIMotherboard185Controller/MSIMotherboard185Controller.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard185Controller/MSIMotherboard185Controller.cpp) | GPL-2.0-or-later | the mystic-why project provided by Aleksandr; T-bond 03 Apr 2020; Adam Honse 06 Mar 2021 |
| `Controllers/MSIMotherboardController/MSIMotherboard112Controller/RGBController_MSIMotherboard112.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard112Controller/RGBController_MSIMotherboard112.cpp) | GPL-2.0-or-later | thombo 17 Dec 2022 |
| `Controllers/MSIMotherboardController/MSIMotherboard162Controller/RGBController_MSIMotherboard162.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard162Controller/RGBController_MSIMotherboard162.cpp) | GPL-2.0-or-later | T-bond 03 Apr 2020; Adam Honse 06 Mar 2021 |
| `Controllers/MSIMotherboardController/MSIMotherboard185Controller/RGBController_MSIMotherboard185.cpp` | [bbc77470a7cb](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/bbc77470a7cba56af60989e54ba910d5ac66a3ac/Controllers/MSIMotherboardController/MSIMotherboard185Controller/RGBController_MSIMotherboard185.cpp) | GPL-2.0-or-later | T-bond 03 Apr 2020; Adam Honse 06 Mar 2021 |

Changes: ported to a Rust freeRGB module (process module under `modules/msi-motherboard/`); behaviour changes are listed in the hand-written sections above.

Generated by mechanical header extraction; not a legal review.
<!-- END GENERATED PROVENANCE -->
