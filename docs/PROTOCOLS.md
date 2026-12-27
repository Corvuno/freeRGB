# Protocols

Labels: **[C]** confirmed on hardware, **[P]** probable (statically evidenced),
**[U]** unknown.

## Corsair Bragi

Modern Corsair peripherals (keyboards, mice, dongles; also the base of the iCUE LINK hub).

### 1. Devices and interfaces
* K70 CORE RGB `1b1c:1bfd`, interface 1, usage page `0xFF42`, usage `0x0001` [C].
  Interface 2 (`0xFF42/0x0002`) carries notifications/input according to the plugin [P].
* Report lengths from the report descriptor: **64 bytes in/out, no report IDs** [C].
  The hidapi write buffer is therefore 65 bytes with a leading `0x00`.

### 2. Message format
Request (after report ID `0x00`): `[target, cmd, args…]`, `target = 0x08 | child_index`
(0 = directly attached device) [C for 0x08].
Response: `[x, cmd, err, data…]` (hidapi on Windows strips the report ID) [C].
`err = 0` → OK.

| cmd | Name | Arguments | Status |
|---|---|---|---|
| `0x12` | Ping | – | [C] |
| `0x02` | GetProperty | `prop:u16le` → value in `data[0..3]` (24-bit LE) | [C] |
| `0x01` | SetProperty | `prop:u16le, value:u24le` | [C] for `mode` only |
| `0x0D` | OpenEndpoint | `handle, endpoint` | [C] |
| `0x05` | CloseHandle | `0x01, handle` | [C] |
| `0x09` | CheckHandle | `handle, 0x00` → `err=3` ⇒ closed | [C] |
| `0x06` | WriteEndpoint | `handle, len:u32le, data…` | [C] |
| `0x07` | StreamEndpoint | `handle, data…` (continuation) | [C] |
| `0x08` | ReadEndpoint | `handle` | [P], not implemented |
| `0x15` | ConfirmChange | (Commander Core) | [P], not implemented |

Error codes [P]: 1 invalid value, 2 packet too long, 3 failed/unsupported,
5 property unsupported, 6 handle not open, 9 read-only.

### 3. Properties
| ID | Meaning | Read on K70 CORE |
|---|---|---|
| `0x03` | mode 1=hardware, 2=software | 1 / 2 [C] |
| `0x11` | VID | `0x1B1C` [C] |
| `0x12` | PID | `0x1BFD` [C] |
| `0x13` | firmware `a.b.c` = bytes 0,1,2 | `1.23.77` [C] |
| `0x41` | layout 1=ANSI, 2=ISO | 2 [C] |
| `0x01` | polling rate (4 = 1000 Hz) | 4 [C] |
| `0x02` | HW brightness 0–1000, **stored in flash according to the plugin** | never written |
| `0x36` | wireless child bitmask (dongles) | [P] |

**Safety rule:** writes only via the allowlist (`Property::is_writable`, currently only
`mode`). SignalRGB sets the flash brightness to 1000 on every start – freeRGB
deliberately does not.

### 4. RGB data
Handles: 0 Lighting, 1 Background, 2 Auxiliary. Endpoints: `0x01` Lighting (planar
`RRR…GGG…BBB`), `0x22` LightingController (`[0x12, 0x00]` + `RGB` per LED).
The K70 CORE accepts `0x22` [C]. LED index = HID usage ID of the key, modifiers
differ (L-Ctrl 105, L-Shift 106, L-Alt 107, L-Win 108, R-Ctrl 109, R-Shift 110,
R-Alt 111, Fn 122) [C for L-Ctrl, L-Shift, L-Win, Fn, R-Ctrl, ISO keys 50/100, Esc].
Buffer: 123 LED slots × 3 + 2 = 371 bytes → 1 write + 6 stream packets.
The K70 CORE requires `target=0x08` in stream packets too and acknowledges each [C]
(without acknowledgement the plugin uses `target=child_index`).

### 5. Sequence (implemented, `freergb-protocols::corsair_bragi`)
connect: ping → read VID/PID/FW/mode → check PID against model → close open handles →
mode software → probe endpoint `0x22` by opening/closing it on the Background handle →
open Lighting handle. Frame: WriteEndpoint + StreamEndpoint(s); on a protocol error the
handle is reopened once. disconnect: optional final colour, close handle, mode hardware.

### 6. Limits / open questions
* Frame rate: 21.9 FPS with per-packet acknowledgement [C].
  ~10 ms, each StreamEndpoint ~1 ms write + ~4.4 ms until its ack – the keyboard's own
  processing dominates. Pipelined streaming (all 6 stream packets first, acks afterwards) gives
  26–27 FPS but hangs the vendor interface after 6 s–2.5 min, also with serialised HID access;
  only a re-plug recovers it [C]. → The K70 CORE requires per-packet acknowledgement.

* Wireless children (dongle, `target 0x09…`) not tested [U].
* Other Bragi models: tables missing; new models only with their own validation.

### 7. Reproducible tests
See `TESTING.md` ("Hardware tests – K70 CORE").

## Corsair iCUE LINK System Hub (`1b1c:0c3f`) – read-only analysis

Implementation: `freergb-protocols::corsair_bragi::link_hub`, CLI `freergb link-probe [--raw]`.
The hub drives fans and the AIO pump, so freeRGB only reads from it so far.

### Interface [C]
IF0, usage page `0xFF42`, usage `0x0001`; 512-byte input/output reports, no report IDs.

### Framing [C]
Request `[0x00 report id, 0x00, target, cmd, args…]`; the hub is target `0x01`
(the plugin sets the `0x08` bit only for lighting writes [P]).
Response (hidapi, report ID stripped) `[0x00, 0x00, cmd, err, data…]`.

Raw exchange 2026-10-18 (hardware mode):
```
> 00 00 01 12            ping            < 00 00 12 00 02
> 00 00 01 02 11 00      get VID         < 00 00 02 00 1c 1b
> 00 00 01 02 12 00      get PID         < 00 00 02 00 3f 0c
> 00 00 01 02 13 00      get firmware    < 00 00 02 00 04 01 90 02   → 4.1.144
> 00 00 01 02 03 00      get mode        < 00 00 02 00 01            → hardware
> 00 00 01 09 01 00      check handle 1  < 00 00 09 03               → closed
> 00 00 01 0d 01 36      open EP 0x36    < 00 00 0d 03               → error 3
```
Opening the child-list (`0x36`), fan-RPM (`0x17`) and temperature (`0x21`) endpoints
fails with error 3 while the hub is in **hardware mode** [C]. The plugin always
switches to software mode before reading them [P].

### Child list (endpoint `0x36`) [C, from a logged packet]
SignalRGB logged one raw child-list response on this machine. Payload after the error
byte: `[0x21, 0x00, slot_count, slot…]`. Every slot is either 8 zero bytes (empty) or
`[0, 0, type, subtype, 0, 0, 0x05, id_len, id[id_len] (ASCII)]`. The logged packet
decodes completely with this rule (15 slots, nothing left over):

| Slot | Type/sub | Model (plugin table) | LEDs |
|---|---|---|---|
| 0–2 | 15/0 | iCUE LINK RX Fan | 8 each |
| 3 | 17/2 | LINK Titan 360 RX (AIO) | 20 |
| 4 | 6/0 | LINK LCD | – |
| 5–11 | empty | | |
| 12, 14 | 27/0 | unknown to the plugin | ? |
| 13 | 2/0 | LX Fan per table [P] | 18 |

The plugin finds slots by scanning for a byte pattern, cuts both type-27 IDs down to
the same value (`000000C0`) and has no entry for type 27. This probably makes it
re-enumerate on every frame, which matches the ~100 MB of repeated log lines [P].


### Sensors and live read (2026-10-18) [C]
`freergb link-probe --software-window` (approved by the user): mode 1 → 2 for three
endpoint reads (~0.1 s), then back to 1; read back by the probe and by an independent
second run. Child list read live matches the logged packet slot for slot.

* Payload of fan RPM (`0x17`): data type `0x25 0x00` (the plugin assumes `0x06`), count 26,
  entries `(status, lo, hi)`; status `0` = valid, `1` = absent.
  Values: idx 1–3 = 728/729/726 rpm, idx 4 = 1698 rpm, idx 13 = 546, idx 14 = 877.
* Payload of temperatures (`0x21`): data type `0x10 0x00`, count 52, same entry layout,
  0.1 °C. Values: idx 0 = 33.1, idx 4 = 33.4, idx 13 = 24.2, idx 15 = 22.9 °C.
* Mapping sensor index → child slot is probably `slot + 1` (RX fans in slots 0–2 →
  idx 1–3, Titan AIO in slot 3 → idx 4 = pump rpm / coolant temperature) [P].
* Error 3 on `OpenEndpoint` in hardware mode; in software mode all three open [C].

### Fans in the service (2026-12-25)
Implementation: `link_hub_fans.rs` (one window, names, stable identities) and
`freergb-daemon/src/link_fans.rs` (when to read).

* Read again on the owner's hub with `freergb link-probe --software-window`, same firmware
  and same chain [C]: idx 1–3 = 1049/1049/1042 rpm, idx 4 = 1972 rpm (AIO pump), idx 14 =
  1240 rpm. Slot 13 is the LX fan, so `index = slot + 1` fits all five. 20 more runs, 5 s
  apart, all ended in hardware mode; each took about 0.6 s including program start.
* The owner saw the lights flicker slightly during these runs and heard no change in the
  fans [C]. Whether the switch or its length causes it is not known.
* The two Commander DUO entries report a temperature but no speed.
* Type numbers other than 1, 2, 6, 15, 17 and 27 are taken from the device table of
  OpenLinkHub (GPL-3.0, facts only, no code) and were never seen here [P].
* The service itself has been tested with a simulated hub only.

Needed before speeds can be set or shown live, in this order:
1. A software session that the service holds: keepalive, watchdog on the speeds, return to
   hardware mode on every exit, and a separate process that does it if the service dies
   (as the fan guard does for Linux headers).
2. The duty endpoint: candidate `0x18`, type `0x0007`, records of channel, mode, duty (see
   COOLING_VALIDATION.md). Never sent by freeRGB. To be proven per firmware on one RX fan
   first. The pump stays at the hub's own setting or 100 %.
3. What fans and pump do in software mode while nobody sends a speed, over hours and under
   load. Only 15 minutes without load were observed (2026-10-18).
4. Lighting in the same session: it exists (`--enable-link-hub`), and without it the
   lights would stay without an effect while the session is held [P].

### Lighting (2026-10-18) [C for RX fans, Titan pump head, LCD ring]
Implementation: `link_hub::{known_lighting_prefix, encode_lighting, lighting_packets,
LinkHubProbe::lighting_test}`, CLI `freergb link-light-test --seconds N` (user-approved).

* Requires software mode. Sequence: mode → software, open Lighting handle 0 on endpoint
  `0x22` (target `0x01`), `WriteEndpoint` with target `0x09` + u32 length (acknowledged),
  then `StreamEndpoint` packets with target `0x01` (not acknowledged). Afterwards close
  handle 0, mode → hardware, read back.
* Payload `[0x12, 0x00]` + RGB per LED, children in chain order. The test sent only the
  known prefix (RX 8 + RX 8 + RX 8 + Titan 20 + LCD 24 = 68 LEDs, 206 bytes); the hub
  accepted the shorter buffer without error for 96 frames.
* User observation: fan 1 red, fan 2 green, fan 3 blue exactly as sent → order and
  8-LED segments of the RX fans [C]. Second run: Titan pump head white and LCD ring
  magenta as sent → 20-LED pump segment and 24-LED LCD ring segment in this order [C].
* Fan and pump RPM stayed stable in software mode without any fan command
  (fans 722–755 rpm, pump 1675–1708 rpm vs. 726–734 / 1693 before) [C, 10 s window].
  The RPM watchdog (abort below 50 %) never triggered. Hardware mode verified afterwards.

### Daemon integration [C]
`LinkHubDevice` (`link_hub_device.rs`) implements `RgbDevice`; `freergbd --enable-link-hub`
opts in (off by default). Layout: one row per lit segment (RX, RX, RX, Titan, LCD = 68 LEDs).
`connect` only from hardware mode → software mode → child list → RPM baseline → open
lighting handle. `RpmWatchdog` (every 2 s; alarm after two consecutive samples that are
missing or < 50 % of the start value on a sensor that spun > 300 rpm) returns the hub to
hardware mode and blocks reconnects until the daemon restarts. Shutdown restores
hardware mode (verified).

### Next steps
Find out whether type 27 has LEDs (it limits the known prefix) and light the LX fan behind it. Fan speeds stay under hardware control;
writing fan or pump speeds is out of scope without explicit approval.

## Corsair Vengeance DDR5 (SMBus) – identified only
`i2c_scan_results.json` [C]: addresses `0x18` and `0x1A` on "AMD PIIX4 Bus 0x0b00",
mapped to `Corsair_Dominator_Ram.js`. SMBus writes to RAM are **risky** (SPD EEPROM
nearby) → only with explicit approval and a dedicated kernel/driver path; deferred.

## Coexistence with SignalRGB [C]
* While SignalRGB runs it keeps the Corsair vendor interfaces busy. On 2026-10-18 a freeRGB
  write during a SignalRGB session left the K70 CORE vendor interface (IF1) refusing all
  output reports (`WaitTimedOut`) even after SignalRGB was stopped; unplugging and
  re-plugging the keyboard fixed it. → Never run both at the same time.
* Killing SignalRGB leaves the iCUE LINK hub in software mode (observed: mode 2). Use
  `freergb link-restore` to return it to hardware mode (verified by read-back).

## Corsair Bragi – session keepalive and pacing [C for the failure, C for the fix]
* 15-min daemon soak (2026-10-18, classic streaming, serialised HID): after ~10 min the
  K70 CORE answered a `StreamEndpoint` with **error 3 (handle closed)** – the keyboard had
  closed the lighting handle on its own. Reopening it then ended in write timeouts and a
  hang until re-plug.
* The SignalRGB plugin pings every 50 s ("Corsair pings every 52 seconds. This will keep the
  device in software mode.") and re-checks the mode every 5 s. freeRGB never pinged.
* Since commit `70fe64b` freeRGB does the same (`Keepalive` in `corsair_bragi/device.rs`):
  ping every 50 s, mode check every 5 s; if the device left software mode it is put back and
  the lighting handle reopened. It also pauses like the plugin: 10 ms before/after control
  commands, 3 ms after `WriteEndpoint`, 1 ms after each `StreamEndpoint`.
* Verification: 20-minute soak passed (K70 21 FPS throughout, no session loss) – `DEVICES.md` #12.

## ASUS AURA USB mainboard controller (`0b05:19af`) – static analysis only [P]
Source: SignalRGB plugin `Asus/Motherboard Controllers/Asus_Motherboard_Controller.js`
(behaviour only). Nothing has been sent to the device yet.

* Interface 2 (`FF72:00A1` on this system [C]); 65-byte reports, report ID `0xEC` as first byte.
* Commands (`0xEC`, cmd, …):

  | cmd | Name | Args | Response | Effect |
  |---|---|---|---|---|
  | `0x82` | firmware / model | – | `data[1]=0x02`, `data[2..18]` ASCII model | read-only |
  | `0xB0` | config table | – | `data[1]=0x30`, table; `[6]` ARGB channels, `[31]` mainboard LEDs, `[33]` 12 V headers | read-only |
  | `0x35` | set mode | `channel, 0, 0, mode` (`0xFF` = direct) | – | **changes the channel mode** |
  | `0x40` | direct colours | `channel (\|0x80 = apply), start, count, RGB…` (≤ 20 LEDs/packet, ≤ 120/channel) | – | colour write |
  | `0x52` | `0xEC 0x52 0x53 0x00 0x01` ("stop using gen 2") | – | – | **unknown – never sent by freeRGB** |

* Channel 4 = mainboard LEDs + 12 V headers; ARGB headers are channels 0…n (offset by 1 on
  boards with a "Polymo" panel). ARGB colour order is configurable (RGB/GRB/…), i.e. it depends
  on the connected strips.
* **Open safety question:** the plugin never restores the previous mode on shutdown; it only
  paints a shutdown colour. A "hand back to hardware" path is unknown, so switching channels
  to direct mode may not be reversible without Armoury Crate or a reboot. Before any write
  test: read-only probe (`0x82`, `0xB0`), find out how to read and restore the current mode,
  and ask the user.

## Corsair wireless receivers and K70 CORE RGB TKL (OpenRGB port) [P]

* Source: OpenRGB `CorsairPeripheralV2Controller`, commit `bbc77470`. Module
  `corsair-peripheral-v2`; details in its `PROVENANCE.md`.
* Receivers `1b1c:1ba6`, `1b66`, `1b65`, `1bdc`, `2b00`: `08 02 12` returns the receiver's
  product ID, `09 02 12` that of the paired device. Everything after that uses `09`.
* K70 CORE RGB TKL `1b1c:2b01`: the Bragi packets above, with every packet acknowledged as on
  the full-size keyboard. That it needs this is an assumption.
* Tests: simulated devices and a byte comparison with the compiled OpenRGB code. No hardware.

## ASUS laptops and Claymore (OpenRGB port) [P]

* Source: OpenRGB `AsusAuraCoreController` and `AsusAuraTUFKeyboardController`, commit
  `bbc77470`. Modules `asus-aura-core` and `asus-aura-usb`.
* Laptops (usage `FF31:0079`, feature report `0x5D`): `B3` sets a zone, `B5` shows it, `BC`
  sends single keys, `BA C5 C4` the brightness, `05 20 31 00 10` asks for the layout.
  `B4` (store) and `BD` (light while booting and sleeping) are never sent.
* Claymore `0b05:184d`: `40 60` asks for the number pad, `41 01` and `41 03` allow remote
  control, `41 00` ends it, `C0 81` sends keys. `50 55` (store) is never sent.
* Tests: simulated devices and a byte comparison with the compiled OpenRGB code. No hardware.

## OpenRGB network SDK (client)

* Sources: the project's `Documentation/OpenRGBSDK.md` (packet ids and data blocks up to
  version 5) and the published openrgb-python documentation (enum values, colour bytes
  `R G B 0`). No OpenRGB code was used.
* Packets used: 0, 1, 40, 50, 100, 1050, 1100, 1101. No packet that saves to a device.
* Tests: hand-written byte fixtures and a simulated server. No real OpenRGB, no hardware.
* Details and limits: [OPENRGB_CLIENT.md](OPENRGB_CLIENT.md).
* The server side uses the same source. It also reads 1051 and 1052, answers 150 and 200
  with empty lists and sends 100. Tested with unit tests and openrgb-python 0.3.8.

## E1.31, DDP and WLED (network LED strips)

* DDP: <http://www.3waylabs.com/ddp/> (header, flags, data type, port 4048).
* E1.31: ANSI E1.31 data packet (root, framing and DMP layers, port 5568, unicast). The
  offsets were checked against a public transcription of the packet layout; the standard
  itself (<https://tsp.esta.org>) could not be opened while writing this.
* WLED: <https://kno.wled.ge/interfaces/json-api/> (`/json/info`).
* Tests: hand-written byte fixtures and loopback receivers. No controller, no hardware.

## Logitech G502 X PLUS (module `logitech`)

* Source: OpenRGB `LogitechHIDPP20Controller`, see `modules/logitech/PROVENANCE.md`.
* HID++ 2.0 long reports (`0x11`, 20 bytes) to receiver 046d:c547 or mouse 046d:c095. Features:
  `0x8071` (lighting control and power), `0x8081` (colour per LED), `0x1D4B` (reconnect event).
  The host/onboard switch (`0x8100`) is left alone, so DPI stays with the mouse or G HUB.
* Shutdown returns the lighting to the mouse. Tests: simulated, and one real mouse through
  the receiver (see PROVENANCE.md).
