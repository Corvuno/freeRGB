# Provenance: freeRGB module `razer-keyboard`

Rust port from **OpenRGB** (https://gitlab.com/CalcProgrammer1/OpenRGB),
commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`, GPL-2.0-or-later (see
`COPYING`). The module is a separate program.

The device table, detector table, report layout and device guard are the ones
of `modules/razer-chroma` (used unchanged as a library; see its
`PROVENANCE.md`).

## Behaviour transfer

| Upstream file/function | Rust | Behaviour |
|---|---|---|
| `Controllers/RazerController/RazerControllerDetect.cpp` | `src/lib.rs :: identify` | Only `DetectRazerControllers` rows whose device has a keyboard layout map |
| `Controllers/RazerController/RazerController/RazerController.cpp` | `src/lib.rs` | Firmware query, brightness to maximum, `SetLEDs` (one report per matrix row with 1 ms gaps, then custom-frame mode) |

## Changes

* Upstream names LEDs per key with `KeyboardLayoutManager`. Here LEDs are named
  by matrix position (`Keyboard LED row.column`); positions without a key are
  sent too and light nothing.
* No layout, variant or serial number query. Only Direct mode.
* The Blade 14 (2021/2022) keep-alive thread is not ported; freeRGB streams
  frames continuously.

## Not ported

Keyboard-layout devices whose matrix type is not standard, extended or linear,
or whose zones do not cover the matrix, stay unsupported.

## Test status

Simulated only: every listed device runs initialize, one frame and shutdown
against a fake device; one frame is checked byte by byte. Not confirmed on
hardware.
