# Provenance: freeRGB module `hyperx-mousemat`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/HyperXMousematController`
(`HyperXMousematController.cpp/.h`, `RGBController_HyperXMousemat.cpp/.h`,
`HyperXMousematControllerDetect.cpp`). Licence of the used files: GPL-2.0-or-later.

## Current state (ported)

| Upstream path | Rust file | Adopted behaviour |
|---|---|---|
| `HyperXMousematController::SendDirect` | `src/report.rs` | three 65-byte feature reports: setup `04 F2 .. 02` (offset 9), then two 16-LED reports, each LED `81 R G B` at stride 4 |
| `DetectHyperXMousematControllers` zone sizes | `src/table.rs`, `src/devices_table.rs` | Fury Ultra and Pulsefire Mat: 15 + 5 LEDs; Pulsefire RGB Mouse Pad XL: 2 LEDs |
| Detector rows | `src/devices_table.rs` | Fury Ultra iface 0; Pulsefire Mat iface 1 usage FF90/FF00; XL iface 1 FF90/FF00 (Windows) and iface 0 usage 0C/01 (Linux) |
| `DeviceUpdateLEDs` | `src/lib.rs::frame` | every frame sends the three reports |

Differences from upstream:
- Upstream reads 32 colour slots even for the 2-LED XL, reading past its vector. Here the
  slots past the device's LEDs are sent as black.
- Upstream's 10 ms keepalive thread is not needed: the daemon pushes a frame every tick.
- The XL detector is registered twice (Windows and Linux usage); the catalog lists both.
- Positions: underglow row 0 (x 0..14), LED strip row 1.

Not ported: nothing else in the upstream controller is needed for Direct mode.

Test status: simulated only, no hardware confirmed.
