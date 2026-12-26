# Installation and first-run wizard

> Seit Dezember 2026 wird das Setup nicht mehr mit Inno Setup gebaut, sondern ist selbst geschrieben (`crates/freergb-installer`, Binary `freergb-setup`). Verhalten, Registry-Schlüssel, `unins000.exe` und die Schalter `/VERYSILENT /DIR= /TASKS= /LOG= /WITHMAINBOARD` bleiben kompatibel.

## Setup since December 2026

`crates/freergb-installer` is one window for installing, updating, repairing and
removing freeRGB, in Slint with the shared design kit `crates/freergb-ui`. German and
English texts live in its own `locales/`.

- **Action**: chosen from the version registered in Windows. An existing
  installation keeps its folder and shortcuts.
- **Package**: the files are appended to the setup program, each as its own XZ
  stream (`payload.rs`), which keeps the download small and still allows single
  files to be unpacked. The XZ checksum turns damaged data into an error.
- **Replacing files**: everything is unpacked next to its target first, then
  swapped in together. If a swap fails, the previous files come back.
- **Motherboard support** (PawnIO driver and service) is selected on a new
  installation, because fans and sensors are a basic function. The first page says
  so and leads to the option. It is not offered on laptops or unknown computer
  types. Updates keep the earlier choice and offer it where it is missing. Silent
  runs need `/WITHMAINBOARD`, because nobody reads the first page there. Switching
  it off removes the service.
- **PawnIO and .NET** are installed and removed without their own windows
  (`-install -silent` is documented in the usage text of PawnIO's setup). A failure
  names the step: download, .NET, driver, runtime, service or account.
- **From the app**: `unins000.exe /MAINBOARD` sets up motherboard support alone,
  without a window. The Cooling page starts it when fans are missing and then calls
  `cooling.mainboard.enable`. Exit code 0 finished, 3010 restart first, others: see
  `mainboard-install-result.json`.
- **Log**: `setup.log` in the program folder has the steps of the last run and what
  the scripts said; the app writes `%APPDATA%\freeRGB\start.log`.
- **Removal** first deletes the autostart entry and disables the service, so
  Windows starts without freeRGB even if a later step fails. If the service's
  own maintenance tool refuses, the user is asked to restart; after that, or in
  safe mode, setup deletes the service directly (`policy::may_force_removal`).
  Profiles and PawnIO are only removed when chosen. `/REMOVEDATA` deletes
  profiles in silent mode.
- **Programs**: `freergb-gui` and `freergb-gui-legacy` are installed next to each
  other; open copies from the installation folder are closed before files change.
- **Afterwards** the app opens by itself as the signed-in user without administrator
  rights: the running desktop is asked to start it, then Task Scheduler
  (`open-app.ps1`; starting `explorer.exe` with a file name did nothing on a real
  PC). Setup waits for the window as long as freeRGB is still starting (at most
  three minutes; Windows may check each new program first, which took 28 seconds
  on a real PC) and says so if none appears. It closes a moment later unless it has something to say. Silent runs never open the app, and on
  Linux an installation as root does not either.
- **Rendering** is software only, so the window needs no graphics driver.
- `FREERGB_SETUP_PREVIEW=<page>` shows sample pages in debug builds.

Tested by `scripts/test-installer.ps1` on a disposable Windows runner with a
synthetic service; `test-open-app.ps1`, `test-open-app-slow.ps1` (stand-ins), `test-pawnio-silent.ps1` and
`test-mainboard-setup.ps1` use the real programs there. A start in real safe mode
and the UAC prompt have not been tested on a real PC.

## First start of the app

`crates/freergb-gui-slint/src/onboarding.rs` covers the window until the service
reports `onboarding.get` as completed. Every step can be skipped, the cross ends
the setup, and Settings opens it again.

1. **Devices**: what was found. One click installs the modules of all chosen
   devices. Devices nobody has confirmed on real hardware are marked "Untested".
2. **Light test**: each connected device glows once (`modules.light_test`) and the
   user says whether it did. "No" shows what to try and links a fault report.
3. **Effect**: six effects that suit any device.
4. **Fans**: every fan the motherboard reports. Each one that turns needs a name, or
   "Don't control". Headers where nothing turns are listed in a closed group. "Spin
   faster" runs one fan at full speed for a few seconds to find it. Without fans the
   step says why there are none and offers the motherboard setup; it is never skipped
   silently.

A setup finished before step 4 existed shows this step alone, once, when the window
starts: only if a turning fan has no name yet, and only within the first half minute,
so that it does not interrupt anyone later. `fans-asked.json` in the settings folder
remembers that the user has seen the step.

Then the tour starts (`src/tour.rs`, `ui/tour.slint`): five one-line notes over the
real pages, each next to the control it is about. Everything else is dimmed, the
control itself can be used. Escape or the cross ends it, Settings starts it again.
Ending the setup early with the cross skips the tour. Without devices it leaves out
the two steps that need one. To add a step, put a `TourSpot` over the control and an
entry into `STEPS`.

Handled on the way: service not running or still starting, missing Linux access
rights, other RGB software, lighting paused, hardware held by the start guard, no
connection to the module source, a failed module, no device found.

Naming controls nothing: the BIOS keeps every fan. The safety notice appears, word
for word, before the first "Spin faster" or the first choice on the Cooling page.
Nothing here starts a curve.

The Cooling page then lists only the named fans, one line each, with four choices
(automatic, quiet, balanced, strong) or an own curve. A fan that freeRGB controls is
always listed, even without a name. All headers with every setting are on the expert
page. Pumps have no curve.

Fans behind an iCUE LINK hub are named in the same step. They show "display only" instead of
a choice, because the hub controls them, and have no "Spin faster". Their speeds are those
from when the page was opened (DECISIONS.md no. 31).

Tested with a simulated service only, not on a real PC.

> The previous GUI has its own wizard (`crates/freergb-gui/src/onboarding.rs`). Mentions of `freergb.iss`, `mainboard-prerequisites.iss` and `features/onboarding` below describe the October 2026 implementation. Its fan identification is step 4 above in the current GUI.

Goal: Installation -> automatic GUI start -> first-run wizard -> safety
confirmation -> device detection -> extension downloads -> fan tests -> GUI.

## Decisions (owner, 2026-10-23)

| Topic | Decision |
|---|---|
| Rights | Setup always runs elevated once (UAC at start) and installs per machine to Program Files: app, LibreHardwareMonitor runtime, .NET 4.8 if missing, PawnIO if missing, protected mainboard service. No component checkboxes. |
| Sources | LHM runtime and notices are bundled in the installer (hash-checked at build time, MPL-2.0). PawnIO has no stated redistribution permission, so the signed official setup is downloaded during installation (fixed SHA-256 + Authenticode signer) and started automatically; its own license dialog may appear once. |
| Fan test | Identification first: one header at a time is held at 100% for a few seconds; the user says which fan reacted, names the header and marks pumps. The guided channel test (100/70/50%) runs only for confirmed normal fans. Pumps and unconfirmed headers are never reduced. |
| Language | English (like the rest of the modern GUI). |
| Liability text | Names "the freeRGB developers"; limitation only to the extent permitted by law, no blanket exclusion. Legal review recommended before release. |
| Extensions | The existing signed hardware-module catalog (`HARDWARE_MODULES.md`). |
| Safety gate | Without the safety acknowledgement the daemon refuses every fan write (sessions, tests, identification, background, unlocks, profiles). RGB lighting is unaffected. |

## Flow

1. **Setup** (`packaging/windows/freergb.iss`): elevated, no task/component
   pages except shortcuts. A progress page shows each step (app files, .NET,
   PawnIO download/verify/install, LHM runtime, protected service) with
   understandable error text and a retry. Already present components are
   detected and skipped. At the end the GUI starts automatically as the
   original (non-elevated) user.
2. **Wizard** (modern GUI, `apps/desktop/src/features/onboarding`): opens on
   first start (daemon `onboarding.get` reports `completed:false`), can be
   reopened from Settings. Steps: Welcome -> Safety (red) -> Devices &
   extensions (existing module setup) -> Motherboard & fans -> Summary.
3. **Daemon**: `safety.get` / `safety.acknowledge` (versioned text, stored in
   the per-user config) gates all fan control; `onboarding.get` /
   `onboarding.complete` / `onboarding.reset` track the wizard; session mode
   `identify` holds one header at 100% for a bounded time, then returns it to
   firmware.

## Safety

RGB lighting and fan control stay separated: the wizard's lighting part only
uses the module/HID path; fan control only the protected mainboard service.
Identification never lowers a duty. The channel test never goes below 50%
and excludes pumps. All existing guards (journal, watchdog, firmware return,
critical temperature) apply. Control keeps running with the GUI closed
(daemon + protected service).

## Status (2026-10-23)

Implemented; not yet run on real hardware or through a real installation:

* Daemon: `onboarding.get/complete/reset`, `safety.acknowledge/revoke`
  (`crates/freergb-daemon/src/onboarding.rs`, text version 1) gate every fan
  write path; session mode `identify` (8 s at 100%, then firmware return).
* Setup: elevated per-machine install, automatic motherboard components with a
  progress page (`mainboard-prerequisites.iss`, `PROGRESS:` lines from
  `install-mainboard.ps1`), bundled LHM runtime, verified PawnIO download, GUI
  opens as the original user, earlier per-user installs are removed first.
  Motherboard components are preselected (silent runs: `/WITHMAINBOARD`) and not
  offered on laptops (`COOLING_SAFETY.md`).
* GUI: `features/onboarding` (welcome, red safety screen, embedded device and
  extension setup, fan identification with header naming and pump marking,
  optional channel test for confirmed fans, summary); reopen and withdraw the
  safety acceptance under Settings -> Setup. New brand assets (`assets/brand`)
  replace the old R/G/B tiles in the modern GUI.

Open: real installer run (UAC, upgrade from a per-user
install), the liability text's legal review, and hardware acceptance of the
identification step (`COOLING_BROAD_SUPPORT_PLAN.md` checklist).
