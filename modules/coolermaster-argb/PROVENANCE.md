# Provenance: freeRGB module `coolermaster-argb`

SPDX-License-Identifier: GPL-2.0-or-later

Upstream: OpenRGB, https://gitlab.com/CalcProgrammer1/OpenRGB, commit
`bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/CoolerMasterController/CMARGBController`
(`CMARGBController.cpp`, `CMARGBController.h`, `RGBController_CMARGBController.cpp`) and
`CoolerMasterControllerDetect.cpp` (`REGISTER_HID_DETECTOR_IPU("Cooler Master ARGB", ..., 0x2516, 0x1011, 0, 0xFF00, 1)`).

| Upstream | Rust | Adopted behaviour |
|---|---|---|
| `GetVersion` (serial `A202011171238` or `A202105291658`) | `lib.rs::probe`, `devices_table::SERIAL_*` | only these two firmware serials are accepted; without a verified serial nothing is written |
| `cm_argb_port_index_to_id` (ports 0..3 → 0x01, 0x02, 0x04, 0x08) | `report::PORT_ID` | ARGB ports only |
| `SetPortLEDCount` (`0x80, 0x0D, 0x02`, zone id, count, colour index 1) | `report::led_count` | one per configured port |
| `SetPortMode` with `CM_ARGB_MODE_DIRECT` (`0x80, 0x01, 0x01, 0x02`) | `report::enable_direct` | sent once at initialisation |
| `SetPortLEDsDirect` (`0x80`/`0x07`, port, count, 60 then 63 data bytes, `+0x80` on the last packet) | `report::direct_frame` | byte layout as upstream |

Not ported: the RGB header (port 5, offset packet layout and static colour mode), the non-direct modes, the
pass-through modes, and the Gen 2 A1 and Small ARGB controllers.
Test status: simulated only. Expected bytes in `src/tests.rs` come from the upstream code (for example data byte 60
starts colour 20 on a 30-LED port). Nothing was tested on hardware.
