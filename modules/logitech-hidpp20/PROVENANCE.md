# Provenance: freeRGB module `logitech-hidpp20`

SPDX-License-Identifier: GPL-2.0-or-later

The freeRGB core and module API (MIT OR Apache-2.0) contain no GPL code; no
SignalRGB code is used. Upstream code is GPL-2.0-or-later and was ported read-only.

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`a4d6ce27d8c031390cefa133e18d0257e3b898f2`, `Controllers/LogitechController`. This is newer
than the commit the other modules use, because the G502 X PLUS code was added later.
The attribution table below is therefore written by hand.

| Upstream | Rust file | Adopted behaviour |
|---|---|---|
| `LogitechControllerDetect.cpp` | `table.rs` | Receiver 046D:C547 and mouse 046D:C095 |
| `LogitechHIDPP20Controller` | `link.rs`, `lib.rs` | Feature lookup, LED discovery, take-over sequence, colour frames with commit, power and reconnect events, hand-back |
| `RGBController_LogitechHIDPP20` | `lib.rs` | G502 X PLUS LED names and positions |

Changes from upstream:
- Only the G502 X PLUS is accepted. The receiver is shared by several products, so the
  name and lighting features of the paired mouse are checked before anything is set.
- Only changed LEDs are sent. The mouse's own power timers are read, never rewritten.
- A mouse that does not answer is treated as asleep and taken over again on return.
- Direct colours only: no effects, brightness, DPI, buttons or profile memory.
- Upstream switches the mouse from its onboard profile to host mode, which also turns off
  its onboard DPI and button settings. This module never touches that switch. Upstream
  does the same for one keyboard (`KEEP_ONBOARD_MODE`); for this mouse it is untested.
- The two preparation effects carry persist byte 1, as upstream and G HUB send them.
  Versions up to 0.1.3 sent 0 to keep the mouse's memory untouched; the G502 X PLUS
  acknowledges that and changes nothing (also documented by OpenGHub, `docs/lighting.md`,
  facts only). The mouse may store these two effects. They are sent at take-over and when
  another program set an effect, with pauses growing from 1 s to 32 s.
- Colours that a busy mouse has accepted are only committed again, not sent again.
- When another program such as G HUB paints over the lighting, the colours are repeated
  with the next frame and once a second, without a new take-over sequence.
- Once a second the module asks who holds the lighting (`GetSWControl`, function 5 of
  0x8071 with first byte 0) and takes it over again when it was lost. The read form is
  documented by Solaar's `RGBControl` setting (`settings_templates.py`, facts only). The
  index of 0x8100 is looked up to notice profile switches; that feature is never called.

Test status: simulated only; not confirmed on hardware.

## Upstream attribution

| Upstream file | URL at commit | SPDX | Copyright / author lines in header |
|---|---|---|---|
| `Controllers/LogitechController/LogitechControllerDetect.cpp` | [a4d6ce27d8c0](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/a4d6ce27d8c031390cefa133e18d0257e3b898f2/Controllers/LogitechController/LogitechControllerDetect.cpp) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/LogitechController/LogitechHIDPP20Controller/LogitechHIDPP20Controller.cpp` | [a4d6ce27d8c0](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/a4d6ce27d8c031390cefa133e18d0257e3b898f2/Controllers/LogitechController/LogitechHIDPP20Controller/LogitechHIDPP20Controller.cpp) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/LogitechController/LogitechHIDPP20Controller/LogitechHIDPP20Controller.h` | [a4d6ce27d8c0](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/a4d6ce27d8c031390cefa133e18d0257e3b898f2/Controllers/LogitechController/LogitechHIDPP20Controller/LogitechHIDPP20Controller.h) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/LogitechController/LogitechHIDPP20Controller/RGBController_LogitechHIDPP20.cpp` | [a4d6ce27d8c0](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/a4d6ce27d8c031390cefa133e18d0257e3b898f2/Controllers/LogitechController/LogitechHIDPP20Controller/RGBController_LogitechHIDPP20.cpp) | GPL-2.0-or-later | no copyright/author line in header |
| `Controllers/LogitechController/LogitechHIDPP20Controller/RGBController_LogitechHIDPP20.h` | [a4d6ce27d8c0](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/a4d6ce27d8c031390cefa133e18d0257e3b898f2/Controllers/LogitechController/LogitechHIDPP20Controller/RGBController_LogitechHIDPP20.h) | GPL-2.0-or-later | no copyright/author line in header |
