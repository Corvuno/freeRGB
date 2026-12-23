# LED strips on the network

freeRGB can drive strips connected to WLED controllers and to any receiver that
understands DDP or E1.31 (sACN).

**Status: tested against local test receivers only.** No test with a real controller
or strip has been done yet.

## Add a strip

There is no page in the GUI yet. `network.set` replaces the whole list:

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
| `protocol` | `wled`, `ddp`, `e131` or `lifx` |
| `leds` | 1 to 4096; required for `ddp` and `e131`; must not be set for `lifx` |
| `universe` | `e131` only: first universe, default 1. 170 pixels per universe (128 with `rgbw`) |
| `rgbw` | `ddp` and `e131`: the strip has a white LED, which gets the common part of red, green and blue |

At most 32 entries. They are stored in `network.json` next to `state.json`.

## What freeRGB contacts

* Only the addresses in this list. No discovery, multicast, broadcast or name lookup.
* Only private, link-local or loopback addresses.
* DDP: UDP port 4048. E1.31: UDP port 5568. WLED: `GET /json/info` on TCP port 80 for
  the LED count and white channel, then DDP.
* LIFX: UDP port 56700, one light per entry. On connect it sends SetLightPower once
  (switches the light on); colour changes go out as SetColor, and only when the colour
  changes. The light's serial is not needed: messages go to its address.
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

## Behaviour

* UDP does not report whether a packet arrived. `ddp` and `e131` devices show as
  connected even if the controller is off.
* On release, E1.31 receivers get the "stream terminated" packet. WLED returns to its own
  effect after its realtime timeout.
* If another program also sends to a strip, the two will flicker. Remove the strip in one
  of them, including OpenRGB.
