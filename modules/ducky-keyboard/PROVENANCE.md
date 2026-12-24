# Provenance: freeRGB module `ducky-keyboard`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/DuckyKeyboardController`
(`DuckyKeyboardController.cpp/.h`, `RGBController_DuckyKeyboard.cpp/.h`,
`DuckyKeyboardControllerDetect.cpp`). Licence of the used files: GPL-2.0-or-later.

## Current state (ported)

| Upstream path | Rust file | Adopted behaviour |
|---|---|---|
| `SendInitialize` | `src/report.rs::init`, `src/lib.rs::initialize_with_zones` | `00 41 01`, sent once on initialize, then 2 ms |
| `SendInitializeColorPacket` | `src/report.rs::colour_start` | `00 56 81 .. 01 .. 08 .. AA AA AA AA` |
| `SendColorDataPacket` | `src/report.rs::colour_data` | packet 0: header and 40 data bytes from 0x19; packets 1 to 7: 60 bytes from 0x05 |
| `SendTerminateColorPacket` | `src/report.rs::colour_end` | `00 51 28 .. FF` |
| `SendColors` / `DeviceUpdateLEDs` | `src/lib.rs::frame` | start, eight data packets, end; every frame |
| `GetUSBPID` / `SetupZones` | `src/devices_table.rs` | 0x0348 Shine 7 / One 2 RGB: 132 keys; 0x0356 One 2 RGB TKL: 108 keys |

Differences from upstream:
- Upstream's colour buffer (155 keys) is partly uninitialised past the device's keys. Here
  those bytes are zero.
- Each write is followed by upstream's 2 ms pause, through `delay_ms`.
- Key positions are a single row; the upstream key-name matrix is not used for display.
- Only Direct colour is ported; the module has no effect modes (upstream DeviceUpdateMode is empty).

Test status: simulated only, no hardware confirmed.
