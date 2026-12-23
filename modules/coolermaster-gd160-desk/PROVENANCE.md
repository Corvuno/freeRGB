# Cooler Master GD160 ARGB Gaming Desk: provenance

Source: OpenRGB commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`.
Files read: `Controllers/CoolerMasterController/CMGD160Controller/CMGD160Controller.cpp` and `.h`,
`RGBController_CMGD160Controller.cpp`, and `CoolerMasterControllerDetect.cpp`
(`DetectCoolerMasterGD160`, PID `COOLERMASTER_GD160_PID` 0x01A9).

Status: **simulated tests only.** Nothing here has been run on a real desk.

## Interface

Upstream registers the desk with `REGISTER_HID_DETECTOR_IPU(..., 0, 0xFF00, 1)`: interface 0, usage page
0xFF00, usage 1.

## Ported path: direct colour only

- First frame, if software control is off: two packets `00 80 07 02 <side> 00 01`, side 1 then side 2
  (`SetControlMode(true)`).
- Every frame: `SendColorData(colors, 0x07, 0x01, 0xFF, true)`. Front side first, then back, each in seven
  packets. The first packet of a side has the header `07 02 <side> 01 FF` and 58 colour bytes. The others
  carry 63 bytes. Index bytes are 0..5, then 0x86. LEDs 0..95 are the front, 96..191 the back.

Upstream sends these with `hid_write` only, so the module does not read.

## Not ported

- `ResetDevice()`, which upstream runs from the constructor. It sends `80 11`, a mode write `80 0B 01 02`
  and `80 18 01 02`. Their effect is not documented, and direct colour does not need them, so the module
  sends nothing at connect.
- `SetMode` (hardware modes, command `0x0B`) and the custom-colour path (`SendColorData` with command `0x10`
  and mode byte `0x80`, used only when the active mode is Custom). Neither is needed for direct colour.

## Shutdown

If the module turned software control on, it sends the two `SetControlMode(false)` packets on exit. This
mirrors upstream's own `SetControlMode(false)` before a mode change. Whether upstream's shutdown does the
same is not verified from the source we have.

## LED layout

Two linear zones of 96 LEDs each, `Front LED 1..96` and `Back LED 1..96`, as upstream `SetupZones`.
The matrix layout puts them in two rows of 96 (rows 0 and 1).
