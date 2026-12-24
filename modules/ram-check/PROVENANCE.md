# Provenance: `ram-check`

SPDX-License-Identifier: GPL-2.0-or-later

A separate program, run by hand. It is not a hardware module: the service does
not start it, and it is outside the main workspace.

| Source | Used for |
|---|---|
| OpenRGB `a4d6ce27`, `ENESMBusControllerDetect.cpp`, `ENESMBusController.cpp` (GPL-2.0-or-later) | recognising an ENE RAM controller, register numbers, firmware names |
| OpenRGB `a4d6ce27`, `i2c_smbus_pawnio.cpp` (GPL-2.0-or-later) | order of PawnIO arguments, name of the shared lock |
| `third_party/SmbusPIIX4.bin` (LGPL-2.1-or-later) | PawnIO's AMD SMBus module, copied unchanged from OpenRGB `a4d6ce27`, SHA-256 `91f9b4b1c39e3d399ce48477a89d8f6bd3e58a2241064a4daec3a1513dff56e5`. Source: `SmbusPIIX4.p` in https://github.com/namazso/PawnIO.Modules. Licence: `PawnIO.Modules-COPYING` |

PawnIO itself is not included; the user installs it from https://pawnio.eu.

## What it can send

`check::allowed` is the complete list, for addresses 0x70 to 0x77 only. The one
write selects which information register is read next, and is only sent after
the part has identified itself as an ENE lighting controller. Left out on
purpose: OpenRGB's address change for sticks that share 0x77, colours, modes,
saving, and every access to the startup data (0x50-0x57), its page selectors
(0x30-0x37) and the power chips (0x48-0x4F).

Status: tested with simulated sticks, and under Wine with a simulated PawnIO
library. Not run on hardware.

Build: `cargo build --release --target x86_64-pc-windows-gnu` in this folder.
