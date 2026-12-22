# Devices through OpenRGB

freeRGB can drive devices it has no driver for, including graphics cards and RAM,
through a running [OpenRGB](https://openrgb.org). OpenRGB does the hardware access;
freeRGB sends it colours. It works only while OpenRGB runs with its SDK server on.

**Status: tested against a simulated server only.** No test with a real OpenRGB
or real hardware has been done yet.

## Switch it on

Off by default. For the opposite direction, see [OPENRGB_SERVER.md](OPENRGB_SERVER.md).

1. In OpenRGB, open the SDK Server tab and start the server.
2. In freeRGB, turn on *Settings > Devices through OpenRGB*, or run
   `freergb ctl openrgb.set '{"enabled":true}'`.
3. The same place, or `freergb ctl openrgb.get`, shows the connection and every controller.

freeRGB only connects to `127.0.0.1`, port 6742 unless `port` is given. The setting is
stored in `openrgb.json` next to `state.json`. `--no-hardware` prevents the connection.

## Who drives which device

Two programs streaming to one device can lock it up, so each device has one owner:

* A USB device in OpenRGB's list belongs to OpenRGB. freeRGB leaves its own driver for
  that vendor and product id closed (`duplicate_of` in `openrgb.get`) and sends the
  colours through OpenRGB.
* freeRGB opens all other devices itself, once OpenRGB's list has not changed for three
  seconds.
* If a listed device cannot be matched to a USB id, freeRGB opens no hardware itself.
  `own_devices_paused` gives the reason. The devices in OpenRGB still work.
* Without a connection, a running OpenRGB stays a conflict as before, and freeRGB
  releases its hardware.
* Pausing lighting, SignalRGB or iCUE also releases the devices behind OpenRGB.
* With a hardware process plugin configured, devices from OpenRGB are not used.
* Cooling plugins keep the device they have and take no new one while connected.

To let freeRGB drive a device itself, disable that device in OpenRGB and rescan there.

## Behaviour

* Only controllers with a `Direct` or `Custom` mode with one colour per LED are driven.
  Modes that save every change to the device are refused, because streaming would wear
  out its memory. `unsupported` gives the reason.
* At most about 30 updates per second per controller; unchanged colours are not resent.
* On release, the mode and per-LED colours from before freeRGB took over come back. A
  previous mode that saves automatically is not restored.
* If OpenRGB closes or stops answering, its devices disappear and return under the same
  id after a restart. Identical devices without a serial number are told apart by their
  order in the list only.

## Protocol

`crates/freergb-openrgb` is MIT/Apache and was written from the
[protocol description](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/master/Documentation/OpenRGBSDK.md)
and publicly documented enum values. It contains no OpenRGB code.

It speaks versions 0 to 5. OpenRGB 1.0 offers version 6 but still accepts older clients.
Version 6 mainly adds fixed controller ids and acknowledgements. Until they are supported,
these limits apply:

* Controllers are addressed by list position. freeRGB stops writing as soon as a new list
  is announced, but colours already on the way can reach a controller that moved.
* An [open OpenRGB 1.0 bug](https://gitlab.com/CalcProgrammer1/OpenRGB/-/work_items/5924)
  returns old state right after a write to older clients. freeRGB does not read back after
  writing. The same report describes a possible mix-up of position and id; whether it
  shows up after hot-plugging needs a test with a real OpenRGB 1.0.
* OpenRGB 1.0 may withhold device locations from clients. Then freeRGB's own devices stay
  paused as described above.
