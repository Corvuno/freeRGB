# Provenance: freeRGB module `coolermaster-mouse`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/CoolerMasterController`
(`CoolerMasterControllerDetect.cpp`, `CMMMController/CMMMController.cpp` and `.h`,
`CMMMController/RGBController_CMMMController.cpp`).

## Detectors

`REGISTER_HID_DETECTOR_IPU` for `DetectCoolerMasterMouse`: VID `2516`, interface `1`, usage page `0xFF00`, usage `1`.
PIDs: `0x0065` MM530, `0x0141` MM720, `0x0165` MM730. MM711 (`0x0101`) is `DetectCoolerMasterMouse711`, with the same interface, page and usage. MM531 (`0x0097`) is commented out upstream and is not listed here.

## Constructor and init calls, compared

| Upstream call | Module | Result |
|---|---|---|
| constructor -> `SendInitPacket()`: `00 41 80`, then read with 250 ms | `initialize` | same bytes, same timeout. The reply is read and ignored, as upstream. |
| constructor -> `GetColourStatus`, `GetCustomStatus`, `GetModeStatus` (reads) | not ported | read-only status; not needed to show colours |
| `SetLedsDirect`: `00 51 A8 00 00`, colours at the positions, then read with 250 ms | `report::direct`, `frame` | same |
| `DeviceUpdateMode` for "Direct" -> `SendUpdate(CM_MM_MODE_CUSTOM)`: `51 30`, mode packet, `51 28` | `report::custom_mode`, `initialize` | same, MM530 and 7xx only (the MM711 controller sends nothing for it) |
| other modes and `SendSavePacket` (`00 50 55`) | not ported | the save packet stores settings; out by rule |

## Byte positions (buffer indices, upstream constants)

- MM530: buttons at mode(5), speed(6), NFI_1(7); wheel at red(11), green(12), blue(13); logo at NFI_2(8), NFI_3(9), brightness(10).
- MM720 and MM730 (7xx branch): buttons at red, green, blue (11..13); wheel at mode, speed, NFI_1 (5..7); logo as above.

## MM711

`CMMM711Controller`: `SetLedsDirect` writes the wheel colour to mode/speed/NFI_1 (5..7) and the logo colour to NFI_2/NFI_3/brightness (8..10). The upstream LEDs are `Scroll Wheel LED` and `Logo LED`. No buttons. Same init packet and direct command as the mice.

## LEDs and colour order

Upstream `RGBController_CMMMController`: `Scroll Wheel` first. MM530 adds `Buttons` and then `Logo`. The 7xx mice have `Scroll Wheel` and `Logo` only, and their buttons are written black.

## Open point (for hardware, not testable here)

On the 7xx branch upstream writes the wheel colour to the mode, speed and NFI_1 bytes and the buttons colour to red, green and blue. This is ported literally. Whether the device shows the wheel colour there is not verified.

Test status: simulated only. Nothing was tested on hardware.
