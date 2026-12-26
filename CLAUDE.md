# CLAUDE.md

freeRGB is beta software for RGB lighting, monitoring and fan control on Windows
and Linux: a Rust background daemon (`freergbd`) plus a native GUI in Slint.
Everything in the repository (code, comments, docs, commits) is in English;
UI text is translated through locale files.

## Commands

The toolchain is pinned in `rust-toolchain.toml`. On Linux, install the libraries
listed in the "Linux system libraries" step of `.github/workflows/ci.yml` first.

```bash
# The three checks CI runs on Windows and Linux; run them before committing
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# While iterating: one crate, one test
cargo test -p freergb-control --locked
cargo test -p freergb-daemon --locked engine::tests

# Process tests that the workspace run does not include
cargo test -p freergb-daemon --features cooling-fixture --test cooling_guard_process --test fan_guard_process --locked
cargo test -p freergb-daemon --features bus-fixture --test bus_process --locked
cargo build -p freergb-cooling-virtual --locked && cargo test -p freergb-modules --test cooling_e2e --locked -- --ignored
```

Run the app without touching hardware:

```bash
cargo run -p freergb-daemon --bin freergbd --locked -- --no-hardware --no-state --virtual-device
cargo run -p freergb-gui-slint --locked                # second terminal
cargo run -p freergb-cli --locked -- ctl devices.list  # call any JSON-RPC method
cargo run -p freergb-cli --locked -- ctl daemon.shutdown
```

JavaScript parts are separate npm projects: `npm test` in `appwrite/community`,
and `npm ci --prefix website && npm ci --prefix apps/admin && npm run build:site --prefix website`
for the website.

`scripts/gate.ps1` uses cargo-nextest, which has stalled on the full workspace
(see `docs/TESTING.md`). Plain `cargo test` is the reference.

## Structure

- `crates/freergb-core`, `-effects`, `-control`: pure logic without I/O (colours
  and layouts, effects, cooling policy and macros).
- `crates/freergb-device-api`, `-hid`, `-protocols`: device traits, HID transport,
  built-in vendor protocols.
- `crates/freergb-daemon`: render engine, device workers, cooling runtime and the
  JSON-RPC API (`api.rs`, documented in `docs/LOCAL_API.md`).
- `crates/freergb-desktop`: foreground application and global shortcuts (Windows, X11)
  for the daemon's `automation.*` methods.
- `crates/freergb-gui-slint`: the shipped GUI (binary `freergb-gui`). It holds no device
  logic; every action is an RPC call through `freergb-client`.
- `crates/freergb-ui`: Slint theme, controls, icons and fonts shared with the installer.
- `crates/freergb-gui`: the launcher, the locale files, and the previous egui GUI, which
  only starts with `freergb-gui --legacy` (binary `freergb-gui-legacy`).
- `crates/freergb-gui-win32`: a second, Win32-only GUI that is not packaged. UI work
  belongs in `freergb-gui-slint` unless told otherwise.
- `crates/freergb-module-api`, `-modules`, `-module-tool`: SDK, host and release tool
  for downloadable hardware modules.
- `modules/<id>`: one separate process per controller family, mostly ported from OpenRGB.
- `providers/`: C# helpers for Windows motherboard and keyboard access.
- `effects/`: WASM effect packages, run by `crates/freergb-effect-host`.
- `website/`, `apps/admin/`, `appwrite/`: website and optional online services.
- `vendor/glib`: patched dependency. Do not edit it; CI checks it against upstream.

The former Tauri/React app (`apps/desktop`) has been removed. Docs or scripts that
still mention it describe an old state, so check the code before following them.

## Rules that are easy to break

**Hardware safety**
- Never run the daemon against real devices, or run hardware tests, without the
  owner's agreement. Use `--no-hardware`; tests use mocks and virtual devices.
- Unknown devices are only listed, never written to. Do not add firmware or flash writes.
- Every protocol command needs documented evidence (`docs/PROTOCOLS.md`) and a
  simulated test.
- Pumps are never slowed down, and an unidentified channel is never treated as a
  case fan. Fan changes must keep the speed floor, the critical-temperature
  response and the fail-safe path. Read `docs/COOLING_SAFETY.md` first.
- "Implemented" and "tested on hardware" are different claims. Never describe
  simulated results as hardware validation.

**Licensing**
- The core is MIT OR Apache-2.0. Code ported from OpenRGB is GPL and stays inside
  `modules/`; never copy it into `crates/`.
- Do not reuse code from SignalRGB or FanControl.

**Code**
- `unsafe` is forbidden by the workspace lints. The few FFI crates that opt out do so
  in their own `Cargo.toml`; do not widen that.
- Effects are pure functions of time, so tests stay deterministic.
- All HID calls go through the global gate in `freergb-hid`. Parallel HID traffic has
  hung a real keyboard.
- The local API uses a named pipe or Unix socket only. Do not add a TCP port.

**Translations**
- Add a new UI key to every file in `crates/freergb-gui/locales/`, not only `en.json`,
  and keep placeholders such as `{name}` unchanged.
- `freergb-gui-slint` offers every locale file; the legacy GUI only those listed in its
  `src/i18n.rs`, because its fonts do not cover every script.

**Generated files: change the source, then run the script**
- `modules/*/src/devices_table.rs`: usually generated by `scripts/openrgb/port-*.mjs`
- `docs/OPENRGB_COMPATIBILITY.md` and `docs/openrgb-compatibility.json`:
  `scripts/openrgb/compat-matrix.mjs`. It asks the built modules what they accept, so build
  every package under `modules/` first (command in `.github/workflows/openrgb-drift.yml`).
  CI fails if the files are out of date after a module change.
- Module devices in `packaging/linux/60-freergb.rules`: `python3 scripts/udev-rules.py`,
  after a change to the compatibility matrix or the module release list
- Progress block in `README.md`, if it has one: `python3 scripts/update-readme-progress.py`, computed
  from the checkboxes in `docs/STATUS.md`. Only tick a box with evidence.
- `assets/badges/code-lines.svg`: updated by a bot on `main`.

## Adding a hardware module

Follow "Adding a module" in `docs/HARDWARE_MODULES.md` and use a small existing module
such as `modules/luxafor` as the template. A module needs `COPYING`, `PROVENANCE.md`,
`module-info.json`, `source-workspace.toml`, tests, and an entry in the root
`Cargo.toml`. Do not add it to `packaging/modules/release-allowlist.txt` without the
owner's approval.

## Releases

**Changing the workspace version on `main` publishes a public release**
(`.github/workflows/release.yml`). Never bump it as part of other work. A release needs:

1. the new version in `Cargo.toml` and `Cargo.lock`
2. the same `[workspace.package]` block in `modules/razer-chroma/source-workspace.toml`
3. `docs/RELEASE_NOTES_<version>.md`
4. a passing `python3 scripts/check-release.py`

## Where to read more

- `docs/HANDOFF.md`: current state and entry point; `docs/STATUS.md`: delivery checklist
- `docs/DECISIONS.md`: design decisions; read before changing architecture
- `docs/ARCHITECTURE.md`, `docs/TESTING.md`, `docs/OPENRGB_PORTING.md`, `docs/I18N.md`
