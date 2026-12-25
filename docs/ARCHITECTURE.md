# Architecture

```
freergb-gui (native, Slint) ── freergb-client ──(JSON-RPC, local IPC)──▶ freergbd
freergb-cli ─────┐
freergb-daemon ──┼─ freergb-protocols ── freergb-device-api ── freergb-core
                 ├─ freergb-hid ──────── freergb-device-api
                 └─ freergb-effects ──── freergb-core
```

* **freergb-core** – Rgb/Hsv, colour correction, LedLayout, Canvas, Frame. No I/O.
* **freergb-device-api** – `HidTransport` (raw reports), `RgbDevice` (identify, connect,
  push_frame, status, disconnect), `VirtualDevice`, `MockTransport`.
* **freergb-protocols** – vendor protocols as pure packet functions plus a state machine
  generic over `HidTransport`; `registry` maps interfaces to adapters.
* **freergb-hid** – hidapi with native backends (Windows/Linux), report descriptor parser.
* **freergb-net** – E1.31, DDP and WLED output (`NETWORK_LEDS.md`).
* **freergb-openrgb** – client and server for the OpenRGB network SDK
  (`OPENRGB_CLIENT.md`, `OPENRGB_SERVER.md`).
* **freergb-effects** – effects are pure functions of time → deterministic tests.
* **freergb-plugins** – `RgbDevice` proxy for explicit native child processes;
  validated JSON manifests, versioned stdio frames and bounded asynchronous I/O.
* **freergb-daemon** – `Engine` (effect → canvas → per-device sampling, colour
  correction, reconnect), JSON-RPC handler, IPC server, hardware scan.

## Runtime (`freergbd`)
* Render thread: `Engine::tick` renders at the target FPS and drops the newest frame into a
  per-device slot; hot-plug rescan every few seconds.
* One worker thread per device owns the device (connect, push, back-off retry,
  disconnect). A slow device skips stale frames (`dropped` counter) instead of slowing the
  others down.
* All hidapi calls in the process go through one global gate (`freergb-hid`): concurrent HID
  traffic during a K70 CORE transfer hung its vendor interface until re-plug (2026-10-18).
  FIFO ticket admission serialises single reports and prevents overtaking waiters.
  Blocking OS calls can still delay the queue; hardware FPS improvement is unmeasured.
* Tokio runtime: IPC server; each request runs `api::handle_line` via `spawn_blocking`
  and briefly locks the engine.
* State: effect and brightness are saved to `%APPDATA%\freeRGB\state.json` (Linux:
  `$XDG_CONFIG_HOME/freergb/state.json`) on every change and restored on start (`--no-state` disables).
  At start every intact settings file is copied to `<file>.bak`; a damaged one is
  kept as `<file>.damaged` and replaced by that copy (`settings_files.rs`). Safety
  consent, unlocks and assigned fans are never restored this way.
* Exit (Ctrl+C or `daemon.shutdown`): stop render thread, `Engine::shutdown` returns
  every device to hardware mode.
* Process plugins reuse device workers/latest-frame slots/backoff. Each proxy owns a
  current-thread Tokio runtime for cancellable child pipe I/O. A failed request kills
  the child and faults that device. Shutdown acknowledgment means the plugin has
  already released hardware; forced termination cannot provide that guarantee.
* Only startup-allowlisted plugin IDs can be started/stopped via API. Configuring one
  hardware plugin excludes built-in adapters because the HID gate is not cross-process.

Principles: transport, protocol and device function are separate; unknown devices are
never written to; property writes go through an allowlist; `unsafe` is forbidden
workspace-wide. Decisions: `DECISIONS.md`.

## Native GUI (`freergb-gui`)

`crates/freergb-gui-slint` (Slint) is the GUI and the launcher's target. It contains no
device or protocol code and needs no webview. A worker thread polls the daemon and
sends queued commands (bursts from slider drags are coalesced per method). The window
only repaints when new state arrives, keeping idle CPU low. Translations are embedded
JSON catalogs ([I18N.md](I18N.md)).

On Windows the software renderer draws the window, because the graphics driver would
take most of its memory ([PERFORMANCE.md](PERFORMANCE.md)); `FREERGB_SOFTWARE_RENDERER=0`
uses the graphics card. Elsewhere the graphics card draws. If that window cannot be
opened, or if the previous start ended before the window was up, the software renderer is
used until the next version (`FREERGB_SOFTWARE_RENDERER=1` forces it). If that fails too, a system message
offers the previous egui GUI, which is also started by `freergb-gui --legacy` or
`freergb-launcher --legacy`.

Closing the GUI leaves the daemon running. `freergb-launcher --daemon-only`
starts only the daemon, including the fixed installed motherboard-provider opt-in;
Windows login startup uses this mode. `--classic`, which old
shortcuts pass, means `--legacy`.

Mainboard monitoring, native cooling sessions/calibration, channel annotations and
keyboard reactions use the daemon APIs. Session authorization, watchdogs,
native acquisition and verified hardware return remain daemon/service concerns.
The GUI never infers that a channel annotation grants hardware write permission.

Global macro hotkeys, foreground application profiles, sensor history/warnings and
the update check live in the GUI process, so hotkeys and application profiles only
work while it is running.

The Tauri/React client (`apps/desktop`) was removed in 0.1.0-beta.7. Its design record
is [GUI_MODERNIZATION.md](GUI_MODERNIZATION.md).
