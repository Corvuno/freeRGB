# Handoff — current entry point (2026-12-22)

Start here. This page says where things are. [STATUS.md](STATUS.md) is the only
checklist for what is done, [OPEN_WORK.md](OPEN_WORK.md) lists what is left. The previous
version is [archived](archive/HANDOFF_2026-11-09.md), with the November run history.

## Repository state

* `main` holds everything, at `0.1.0-beta.10`. Work on one branch per task from `main`,
  with one pull request.
* The GUI is `crates/freergb-gui-slint` (Slint, binary `freergb-gui`). The previous
  egui app `crates/freergb-gui` is shipped as `freergb-gui-legacy` for debugging. The
  Tauri/React client (`apps/desktop`) was removed in beta.7. `apps/admin` is the
  community admin panel, not a client. `crates/freergb-gui-win32` is a Win32 GUI in
  the workspace that the installer does not ship.
* Windows and Linux setup is the self-written `crates/freergb-installer`, not Inno Setup.
* GitHub Actions runs again. CI skips the heavy jobs for changes that only touch docs.

## Where to read

| Area | State | Details |
|---|---|---|
| RGB core, effects, profiles, audio/screen | Implemented | [ARCHITECTURE.md](ARCHITECTURE.md), [LOCAL_API.md](LOCAL_API.md) |
| Native devices | K70 CORE and iCUE LINK hardware-validated; ASUS Aura USB, Gigabyte Fusion 2 and ASRock Polychrome mock-tested | [DEVICES.md](DEVICES.md), [MAINBOARD_RGB.md](MAINBOARD_RGB.md) |
| OpenRGB GPL process modules | In `modules/`, none hardware-accepted | [OPENRGB_PORTING.md](OPENRGB_PORTING.md), [OPENRGB_COMPATIBILITY.md](OPENRGB_COMPATIBILITY.md) |
| Hardware module system | Signed catalog, atomic install, brokered processes | [HARDWARE_MODULES.md](HARDWARE_MODULES.md), [SMBUS_SIMULATION.md](SMBUS_SIMULATION.md) |
| Fan control and cooling plugins | Mostly simulated; one motherboard partly accepted | [COOLING.md](COOLING.md), [COOLING_ACCEPTANCE.md](COOLING_ACCEPTANCE.md), [COOLING_PLUGINS.md](COOLING_PLUGINS.md), [FAN_COVERAGE.md](FAN_COVERAGE.md) |
| Macros, effect plugins | Implemented, simulated | [MACROS.md](MACROS.md), [EFFECT_PLUGINS.md](EFFECT_PLUGINS.md) |
| GUI and translations | Native egui app; only part of the text is translated | [ARCHITECTURE.md](ARCHITECTURE.md), [I18N.md](I18N.md) |
| Installation and releases | Own installer; Windows and Linux packages | [INSTALL.md](INSTALL.md), [UPDATES.md](UPDATES.md) |
| Legal | Drafts, not legal advice | [RELEASE_FIX_PLAN.md](legal/RELEASE_FIX_PLAN.md), [OWNER_DECISIONS.md](legal/OWNER_DECISIONS.md) |

## Fan-control acceptance so far

The first owner session on the ASUS PRIME X870-P WIFI (NCT6701D) passed A0, A1, pump
safety, R2 and R4. The R5 fine sweep, the R5b and R5c re-tests and blocks B–G are still
open. Follow [07-hardware-acceptance.md](promts/fancontrol/07-hardware-acceptance.md)
and run it with no parallel builds on the machine.

## Verification

`scripts/gate.ps1` runs the full local gate. The same checks by hand:
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked`, plus the feature-gated process tests in
`.github/workflows/ci.yml`. Details and history: [TESTING.md](TESTING.md).

## Licensing rule

Core is MIT/Apache-2.0. Code ported from OpenRGB (GPL-2.0-or-later) lives only in
separately built process modules under `modules/`. FanControl is used only as a
feature reference (no code). See [DECISIONS.md](DECISIONS.md).
