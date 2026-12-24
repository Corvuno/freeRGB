# Provenance: `ram-lights`

SPDX-License-Identifier: GPL-2.0-or-later

Two separate programs: `ram-check` only looks for sticks and is run by hand,
`ram-service` is a Windows service that lights them for freeRGB. Neither is a
hardware module, and both are outside the main workspace. See
`docs/RAM_LIGHTING.md`.

| Source | Used for |
|---|---|
| OpenRGB `a4d6ce27`, `ENESMBusControllerDetect.cpp`, `ENESMBusController.cpp` (GPL-2.0-or-later) | recognising an ENE RAM controller, register numbers, firmware names, order of the colour writes, address change |
| OpenRGB `a4d6ce27`, `i2c_smbus_pawnio.cpp` (GPL-2.0-or-later) | order of PawnIO arguments, name of the shared lock |
| `third_party/SmbusPIIX4.bin` (LGPL-2.1-or-later) | PawnIO's AMD SMBus module, copied unchanged from OpenRGB `a4d6ce27`, SHA-256 `91f9b4b1c39e3d399ce48477a89d8f6bd3e58a2241064a4daec3a1513dff56e5`. Source: `SmbusPIIX4.p` in https://github.com/namazso/PawnIO.Modules. Licence: `PawnIO.Modules-COPYING` |

PawnIO itself is not included; the user installs it from https://pawnio.eu.

## What they can send

`bus::allowed` is the complete list, for addresses 0x70 to 0x77 only, in three
steps: `ram-check` may only look, `ram-service` may also show colours, and only
with `--give-addresses` may it give sticks that share 0x77 their own address.
Left out on purpose: modes, saving, and every access to the startup data
(0x50-0x57), its page selectors (0x30-0x37) and the power chips (0x48-0x4F).

Status: `ram-check` 0.1.1 found two Trident Z5 RGB sticks on a real PC. Colours
and the address change are tested with simulated sticks, and under Wine with a
simulated PawnIO library, not on hardware.

Build: `cargo build --release --target x86_64-pc-windows-gnu` in this folder.
