# Programs written for OpenRGB

Programs that control [OpenRGB](https://openrgb.org) through its SDK can control
freeRGB instead: game integrations, home automation, scripts.

**Status: tested with [openrgb-python](https://github.com/jath03/openrgb-python) 0.3.8
(protocol 4) against virtual devices on Linux.** Other programs and real hardware are
untested.

## Switch it on

Off by default.

1. Close OpenRGB, or choose another port: both use 6742 by default.
2. In freeRGB, turn on *Settings > Let programs made for OpenRGB control freeRGB*, or run
   `freergb ctl openrgb.server.set '{"enabled":true}'`.
3. In the other program, connect to `127.0.0.1`, port 6742.

`openrgb.server.get` shows whether it listens, who is connected and which devices
currently show a program's colours. The setting is stored in `openrgb-server.json`
next to `state.json`. The cooling-only service (`--cooling-service`) never listens.

## What a program gets

* Every connected device with LEDs, each with one mode, `Direct`, and one zone.
  Keyboards and other grids carry their matrix.
* Setting all LEDs, the zone or a single LED. Other modes, saving, zone resizing,
  profiles and plugins are not offered; those requests are ignored or answered empty.
* Colours stay after the program leaves, as with OpenRGB. Choosing an effect or
  profile in freeRGB takes every device back; a program that keeps streaming takes
  its devices again with its next update. Switching the server off also releases them.
* freeRGB's brightness settings and motherboard header settings still apply.
* Lighting only. No program can change fans or pumps through this port.

## Safety

* The port is bound to `127.0.0.1`, so other computers cannot reach it. The protocol
  has no password: any program or user **on this computer** can change the lights
  while the server is on.
* A connection that sends anything else, such as a web page's request to
  `localhost`, is closed at the first bytes. At most 16 programs can connect.
* freeRGB's own [OpenRGB client](OPENRGB_CLIENT.md) is refused, and the two cannot be
  set to the same port, so freeRGB cannot feed its colours back into itself.
* A program started as `openrgb` (such as OpenRGB's own window used as a client) still
  counts as conflicting software, so freeRGB releases its hardware while it runs.

The server lives in `crates/freergb-openrgb` (protocol, MIT/Apache, written from the
[protocol description](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/master/Documentation/OpenRGBSDK.md),
no OpenRGB code) and `crates/freergb-daemon/src/openrgb_server.rs`.
