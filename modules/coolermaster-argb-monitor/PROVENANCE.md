# Cooler Master GM27-FQS and GM34-CWQ ARGB monitors: provenance

Source: OpenRGB commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`.
Files read: `Controllers/CoolerMasterController/CMMonitorController/CMMonitorController.cpp` and
`RGBController_CMMonitorController.cpp`, and `CoolerMasterControllerDetect.cpp`
(`DetectCoolerMasterMonitor`, PIDs `COOLERMASTER_GM27_FQS_PID` 0x01BB and `COOLERMASTER_GM34_CWQ_ARGB_PID` 0x01BF).

Status: **simulated tests only.** Nothing here has been run on a real monitor.

## Interface

Upstream registers both monitors with `REGISTER_HID_DETECTOR_IPU(..., 0, 0xFF00, 1)`, so the interface is 0,
the usage page 0xFF00 and the usage 1.

## Ported path: direct colour only

- First frame, if software control is off: `00 80 07 02 02 00 01` (`SetSoftwareModeEnabled(true)`).
- Every frame: seven packets from upstream `SendDirect`. The first has the header `07 02 02 01 80` with
  58 colour bytes, the rest carry 63 bytes each, 436 bytes in all. Index bytes are 0..5, then 0x86.
  The 47 LEDs fill the first 141 bytes.

Upstream sends these with `hid_write` only, so the module does not read.

## Not ported

- `SetMode` (the hardware modes, command `0x0B`) and `SetCustomMode` (custom colours, command `0x10`).
  Neither is needed for direct colour, and their effect on stored device state is not documented.
- The constructor, which sends nothing upstream.

## Shutdown

The module sends `00 80 07 02 02 00 00` once if it turned software control on. This mirrors upstream's own
`SetSoftwareModeEnabled(false)` before a mode change. Whether upstream's shutdown does the same is not verified
from the source we have.

## LED layout

One strip of 47 LEDs, named `1` to `47`, as upstream `SetupZones`. The matrix layout is a 47 x 1 row.
