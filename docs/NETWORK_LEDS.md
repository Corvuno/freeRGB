# LED strips on the network

freeRGB can drive strips connected to WLED controllers and to any receiver that
understands DDP or E1.31 (sACN).

**Status: tested against local test receivers only.** No test with a real controller
or strip has been done yet.

## Add a strip

In the app: **Devices** > **Add network light**. The gear on its card changes or
removes it.

From the command line, `network.set` replaces the whole list:

```
freergb ctl network.set '{"devices":[
  {"name":"Desk","address":"192.168.1.50","protocol":"wled"},
  {"name":"Shelf","address":"192.168.1.51","protocol":"ddp","leds":120},
  {"name":"Wall","address":"192.168.1.52","protocol":"e131","leds":300,"universe":1}
]}'
freergb ctl network.get
```

| Field | Meaning |
|---|---|
| `address` | IP address of the controller (no host names) |
| `protocol` | `wled`, `ddp`, `e131`, `lifx` or `yeelight` |
| `leds` | 1 to 4096; required for `ddp` and `e131`; must not be set for `lifx` or `yeelight` |
| `universe` | `e131` only: first universe, default 1. 170 pixels per universe (128 with `rgbw`) |
| `rgbw` | `ddp` and `e131`: the strip has a white LED, which gets the common part of red, green and blue |

At most 32 entries. They are stored in `network.json` next to `state.json`.

## What freeRGB contacts

* Only the addresses in this list. No discovery, multicast, broadcast or name lookup.
* Only private, link-local or loopback addresses.
* Yeelight: TCP port 55443, one light per entry. Connects, switches the light on once
  (`set_power`), then sends `set_rgb` only when the colour changes,
  at most ten times a second. If the light closes the connection, freeRGB connects again. LAN control must be
  enabled in the Yeelight app (Device, Settings, LAN Control). No SSDP discovery.
* DDP: UDP port 4048. E1.31: UDP port 5568. WLED: `GET /json/info` on TCP port 80 for
  the LED count and white channel, then DDP.
* LIFX: UDP port 56700, one light per entry. On connect it sends SetLightPower once
  (switches the light on); colour changes go out as SetColor. An unchanged colour is
  repeated every five seconds, because the light does not confirm messages. The light's serial is not needed: messages go to its address.
* Nothing while lighting is paused, while SignalRGB or iCUE runs, or with `--no-hardware`.
* These protocols have no password or encryption. Anyone on the network can send to
  such a controller, and can read the colours.

## LIFX lights

`{"name":"Lamp","address":"192.168.1.60","protocol":"lifx"}`. One light, one colour
(the whole frame's first colour). Messages are built from the public LIFX LAN
protocol documentation: header and SetColor (102) and SetLightPower (117) layouts, and
HSBK colour units (lan.developer.lifx.com, pages "packet contents", "changing a device",
"representing color with HSBK"). No OpenRGB code was used. Kelvin is fixed at 3500. The
light is not switched off when freeRGB stops (last colour stays).

**Tested against byte layouts in unit tests and a local UDP receiver only. Not tested
with a real LIFX light.**

## Yeelight lights

`{"name":"Lamp","address":"192.168.1.61","protocol":"yeelight"}`. One light, one colour.
Commands follow the Yeelight Inter-Operation Spec (JSON lines with CRLF; `set_power`
and `set_rgb` with `"sudden"` and duration 0; rgb as r*65536+g*256+b). The spec was read
through a public mirror, <https://numberonebot.github.io/yeelight-client/commands> and
<https://numberonebot.github.io/yeelight-client/protocol>, not the original PDF.
The light's replies and state pushes are read and discarded.

**Tested with unit tests and a local TCP listener only. Not tested with a real Yeelight.**

## Behaviour

* UDP does not report whether a packet arrived. `ddp` and `e131` devices show as
  connected even if the controller is off.
* On release, E1.31 receivers get the "stream terminated" packet. WLED returns to its own
  effect after its realtime timeout.
* If another program also sends to a strip, the two will flicker. Remove the strip in one
  of them, including OpenRGB.

## Lamps not yet supported, and why

Only lamps whose local protocol is documented by the vendor are built into the core
(LIFX, Yeelight). The rest wait for a separate GPL module based on OpenRGB. That needs a
network path for modules first, which is planned as its own piece of work.

| Family | Reason |
|---|---|
| Govee | Only community sources for the command format; the official LAN page was not reachable. |
| Philips Hue | The local API docs were behind a login; the current API needs HTTPS with the bridge certificate. |
| Nanoleaf | The official OpenAPI page redirects to the forum; no protocol details were found. Pairing needs a token. |
| Philips WiZ | Only community reverse engineering; no public documentation. |
| Kasa | Only community reverse engineering, with an encrypted protocol. |
| Elgato Key Light | The HTTP API is not official documentation. |
