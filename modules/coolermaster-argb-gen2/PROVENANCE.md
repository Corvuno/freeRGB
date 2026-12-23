# Provenance: freeRGB module `coolermaster-argb-gen2`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`,
`Controllers/CoolerMasterController/CMARGBGen2A1Controller` (GPL-2.0-or-later;
Morgan Guimard, Fabian R, Daniel Clark) and the three detector lines in
`CoolerMasterControllerDetect.cpp`.

Ported: the port generation, Gen 1 geometry and Gen 2 topology reads, the
realtime mode switch (on and off) and the realtime colour reports.

Not sent: save to flash, port generation and geometry writes, effects, custom
colours, identify, remap, overlay, multilayer mode, UID, reset and refresh.
Upstream only writes to flash through its explicit save action, which the
realtime path does not use. That realtime mode itself leaves nothing stored is
read from this structure, not measured.

Differences: the LED count of a Gen 1 port cannot be changed here. It is the
value upstream shows before a user sets one.

Test status: simulated only, not confirmed on hardware.
