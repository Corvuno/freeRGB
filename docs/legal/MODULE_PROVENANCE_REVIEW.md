# Origin review of the locked hardware modules

Engineering review of all 96 modules that are not on `packaging/modules/release-allowlist.txt`. It is not a legal opinion, and the review itself unlocked nothing. The groups and notes below describe the state of that review; the current release list is the one in "Byte-level check before release". Release is the owner's decision (`OWNER_DECISIONS.md`, D2/D3): on 2026-12-22 the owner first approved the 47 group A modules and then decided that further modules are released automatically once licence and simulation have been checked.

## What was checked

- OpenRGB at the pinned commit `bbc77470a7cba56af60989e54ba910d5ac66a3ac`: SPDX line and header text of the upstream files of each module.
- Every `scripts/openrgb/port-*.mjs` was re-run and its output compared with the committed tables (after `cargo fmt`).
- Which matrix entries each module accepts. The counts are those of [PR 25](https://github.com/leotrax3d/freeRGB/pull/25), which sends `identify` to every built module with the interface values OpenRGB registers.
- `cargo test` for all 97 module packages: 461 passed, 0 failed.
- Device tables without a generator were only cross-checked by product ID against upstream.

Not checked: a line-by-line comparison of the Rust code with upstream, the source archive build, real hardware, and the licences of the projects named inside upstream headers (leddy, Annemone, ApexCtl, rivalcfg, ckb-next, tuxedo-drivers, bparker06/msi-keyboard).

## Findings

1. **The compatibility matrix overstates support.** It marks 1081 entries in modules as "implemented". The 96 locked modules hold 880 of them, but accept only 384. An unlock does not add 880 devices. 124 of the gap are MSI mainboards with wrong identifiers (see group B).
2. **SteelSeries Apex.** `SteelSeriesApexController.cpp/.h` say "New driver based on SignalRGB Plugins" and freeRGB ports its key table and packets (14 Apex detector rows use this path). The repository `gitlab.com/signalrgb/signal-plugins` reports no licence (checked 2026-12-22). That OpenRGB ships the file under GPL does not prove the right to do so. **Update 2026-12-23:** this path was removed from the module.
3. **`--list-devices` lists unsupported devices** in several modules. The release workflow packs that list into the module catalog.
4. **Several modules are not runnable:** their `main.rs` never calls the module SDK.
5. **The source job would fail** for modules whose committed table differs from the generator output. `cherry` also has a second, outdated generator (`port-cherry-keyboard-devices.mjs`) that would overwrite the table with a reduced one.
6. **GPL-2.0-only upstream files** exist for Lian Li UniHub SL, Mountain Everest 60 and two Gigabyte device files. The modules do not port them. Porting them would change the module licence.
7. No module other than the cooling plugins has a licence conflict in the files it names as ported, apart from the open point in finding 2.

## Pending change: PR 38

This review describes `main` including [PR 25](https://github.com/leotrax3d/freeRGB/pull/25). [PR 38](https://github.com/leotrax3d/freeRGB/pull/38), open at the time of writing, fixes the defects behind findings 3 and 4. By its compatibility matrix the locked modules would accept 552 entries instead of 384:

- `msi-motherboard` (124) and `lexip-mouse` (1) start matching their devices (group B).
- 17 group D modules start accepting devices: the `asus-aura-headset-stand`, `-monitor`, `-mouse`, `-mousemat`, `asus-monitor`, `instant-mouse`, `msi-monitor72`, `nzxt-hue1`, `turtle-beach-kp7`, `zalman-z-sync` and seven `roccat-*` modules.
- Groups A and C keep their counts.

Re-check the moved modules (origin of the changed lines, `--list-devices`, generator output) before unlocking any of them.

## Recommendation by group

### A. Ready for release after owner sign-off (47 modules, 196 claimed entries)

Unlock. Origin is documented, licence fits, every matrix entry is claimed by the module.

`acer-nitro-hid-keyboard`, `acer-nitro-hid-led`, `amd-wraith-prism`, `annepro2`, `aoc-mouse`, `aoc-mousemat`, `areson`, `cherry`, `clevo-lightbar`, `coolermaster-mm712`, `corsair-commander-core`, `corsair-hydro-platinum`, `corsair-k55-pro-xt`, `corsair-k65-mini`, `corsair-lighting-node`, `creative-soundblaster-xg6`, `cryorig-h7-quad-lumi`, `dark-project`, `dream-cheeky`, `gamesir`, `gigabyte-aorus-mouse`, `hp-omen-30l`, `hyperx-microphone-v2`, `hyperx-mouse`, `intel-arc-a770-le`, `ionico`, `lego-dimensions-toypad`, `lenovo-motherboard-led`, `luxafor`, `madcatz-cyborg`, `msi-3-zone`, `msi-optix`, `n5312a`, `nvidia-esa`, `nzxt-hue2`, `nzxt-mouse`, `patriot-viper-mouse`, `redragon-mouse`, `roccat-burst-core`, `roccat-burst-pro-air`, `sayo-device`, `skydimo-hid`, `tecknet`, `thermaltake-poseidon-z-rgb`, `thermaltake-riing`, `thingm-blink`, `xpg-summoner-keyboard`

### B. Fix first, then release (10 modules, 112 claimed entries)

Keep locked until the named defect is fixed. No licence obstacle was found.

`corsair-peripheral`, `drgb`, `evision-keyboard`, `gigabyte-aorus-laptop`, `hyperx-keyboard`, `lenovo`, `lexip-mouse`, `logitech`, `msi-motherboard`, `nollie`

### C. Origin not established for part of the code (1 modules, 76 claimed entries)

Keep locked. The Apex Direct path was removed on 2026-12-23; the re-check of the other
devices is still to be done (open points in `modules/steelseries/PROVENANCE.md`).

`steelseries`

### D. Nothing to release (36 modules, 0 claimed entries)

Keep locked. The module drives no device.

`a4tech`, `asus-aura-core`, `asus-aura-headset-stand`, `asus-aura-monitor`, `asus-aura-mouse`, `asus-aura-mousemat`, `asus-aura-usb`, `asus-legacy-usb`, `asus-monitor`, `coolermaster`, `corsair-peripheral-v2`, `das-keyboard`, `evga-usb`, `fnatic-streak`, `gaizonggai`, `gigabyte-rgbfusion2`, `instant-mouse`, `lianli`, `mountain-keyboard`, `msi-keyboard`, `msi-laptop`, `msi-monitor72`, `nzxt-hue1`, `roccat`, `roccat-elo`, `roccat-horde-aimo`, `roccat-kone-aimo`, `roccat-kone-pro`, `roccat-kone-pro-air`, `roccat-kone-xp`, `roccat-sense-aimo`, `royuan-keyboard`, `sinowealth`, `sony-gamepad`, `turtle-beach-kp7`, `zalman-z-sync`

### E. freeRGB's own cooling plugins (2 modules, 0 claimed entries)

`cooling-virtual`: no origin concern. `corsair-link-cooling`: keep locked until the protocol question FR-015 is answered.

`cooling-virtual`, `corsair-link-cooling`

## Byte-level check before release (2026-12-22)

The group review above covered origin, licence, device tables and packaging. Before release, the packets of each candidate were also compared by hand with the upstream C++ at the pinned commit: report bytes, transport (output or feature report) and the initialisation a device needs before it shows colours. Passing module tests had not caught the errors, because several tests asserted the same wrong bytes. All of this is simulation; none of it is hardware validation.

Corrected in this check: `amd-wraith-prism`, `cherry`, `coolermaster-mm712`, `corsair-peripheral`, `dark-project`, `drgb`, `gigabyte-aorus-laptop`, `hp-omen-30l`, `lego-dimensions-toypad`, `lenovo`, `lenovo-motherboard-led`, `logitech`, `nollie`, `nzxt-hue2`, `roccat-burst-pro-air`, `roccat-horde-aimo`, `roccat-kone-aimo`.

Also checked and on the allowlist: `asus-aura-mouse` with its Static-mode mice, `hyperx-microphone` (a 15 ms pause before the apply report was added), `hyperx-alloy-origins-core`, the Burst Pro in `roccat-burst-core`, `razer-keyboard` and `razer-chroma`. For the two Razer modules the whole device and detector tables were compared with upstream by script (201 devices, 205 detector rows, no difference), and the report layout, checksum, frame, brightness and custom-mode packets by hand. `gaizonggai` (five PIDs, #50) and `hyperx-alloy-origins` (#56) passed the same comparison. `corsair-peripheral-v2` (eight wired mice and the K55 RGB PRO, #49 and #55) passed after its restore-to-hardware-mode and reply handling were fixed. `a4tech` (PR 64) passed the same check: control, keyboard and mouse reports and the
mouse layouts match upstream. `coolermaster-argb` (PR 60 and 71) passed after its package gained the probe policy that runs the firmware check and ports were capped at 48 LEDs. `hyperx-eve-1800` (PR 72) passed with packets and detector matching upstream. `hyperx-alloy-origins-60-65` (PR 68 and 73) passed once it used the upstream interface per operating system and kept the matrix width. `hyperx-alloy-elite-2` (PR 75) passed with packets, matrix and per-system detectors matching upstream. `corsair-peripheral-v2` is off the list again until the K70 keyboards added by PR 77 read the keyboard's ANSI, ISO or JIS layout (`GetAddress(0x41)`) as OpenRGB does; their key tables match upstream. After PR #93, asus-aura-usb, coolermaster-argb-gen2, evga-usb, lianli and
sinowealth were compared with the OpenRGB sources at the pinned commit and
added to the list; corsair-peripheral, drgb, lenovo, nollie and razer-chroma
were rechecked and stay on it. The files they port are GPL-2.0-or-later; the
GPL-2.0-only Uni Hub SL is not ported. That the Cooler Master Gen 2 realtime
mode stores nothing rests on upstream saving through a separate command and not
offering saving for Direct mode, the same ground as for the other modules. All
of this is simulation only.

`acer-nitro-hid-led` left the list: it matches the same interface as `acer-nitro-hid-keyboard`,
and upstream drives both from one controller. The keyboard module (0.1.1) now sends that LED too.

`corsair-peripheral-v2` is back on the list with the keyboards of PR #87, except the K57,
which the module no longer claims. K100 keyboards are no longer probed for the light
endpoint.

`sony-gamepad` (PR #83): the DualShock 4 and DualSense reports match upstream; it is on the
list after its device list, which was still empty, was filled.

The nine modules of PR #107 (Wooting V1 to V3 and six Cooler Master families) passed and are on
the list. Two needed a fix first: the MM530 and MM7xx mice now enter custom mode as upstream
does, and the MP750 mousepad switches to Static for direct colours.

The current list is `packaging/modules/release-allowlist.txt`.

Held back:

- `corsair-commander-core`: like upstream, it switches the Commander Core into software mode on start. The unit then no longer runs its own hardware fan curve while the module is connected. It needs a cooling review (`docs/COOLING_SAFETY.md`).
- `msi-motherboard`: builds the 112-byte settings packet from zeros instead of the board's read-back.
- `steelseries`: group C.

## Per module

"Devices" is claimed/listed entries in the compatibility matrix. Authors are taken mechanically from upstream file headers. Source files with links and the deviations from upstream are in each `modules/<id>/PROVENANCE.md`.

| Module | Devices | Upstream controller | Authors | Licence | Notes |
|---|---|---|---|---|---|
| a4tech | 0/6 | A4TechController | Chris M (Dr_No), Mohammed Julfikar Ali Mahbub (o-julfikar) | GPL-2.0-or-later | - |
| acer-nitro-hid-keyboard | 1/1 | AcerNitroHidKeyboardController | not found in headers | GPL-2.0-or-later | - |
| acer-nitro-hid-led | not in the matrix | AcerNitroHidKeyboardController | not found in headers | GPL-2.0-or-later | - |
| amd-wraith-prism | 1/1 | AMDWraithPrismController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| annepro2 | 5/5 | AnnePro2Controller | Sergey Gavrilov (DrZlo13) | GPL-2.0-or-later | header: reverse engineered (Annemone project) |
| aoc-mouse | 1/1 | AOCMouseController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| aoc-mousemat | 1/1 | AOCMousematController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| areson | 6/6 | AresonController | Morgan Guimard (morg) | GPL-2.0-or-later | header credits a third person for the CRC |
| asus-aura-core | 0/5 | AsusAuraCoreController | Adam Honse (CalcProgrammer1), Chris M (Dr_No) | GPL-2.0-or-later | table differs from generator output (header line); `--list-devices` prints 5; upstream laptop device files have no SPDX/author header (nothing ported from them) |
| asus-aura-headset-stand | 0/3 | AsusAuraUSBController | Mola19 | GPL-2.0-or-later | no module host: only `--list-devices` |
| asus-aura-monitor | 0/3 | AsusAuraUSBController | Mola19 | GPL-2.0-or-later | no module host: only `--list-devices` |
| asus-aura-mouse | 0/10 | AsusAuraUSBController | Adam Honse (CalcProgrammer1), Chris M (Dr_No) | GPL-2.0-or-later | no module host: only `--list-devices` |
| asus-aura-mousemat | 0/2 | AsusAuraUSBController | Adam Honse (CalcProgrammer1), Mola19 | GPL-2.0-or-later | no module host: only `--list-devices` |
| asus-aura-usb | 0/82 | AsusAuraUSBController | Mola19, Adam Honse (CalcProgrammer1), Chris M (Dr_No), Cooper Hall (geobot19 / Geo_bot), Martin Hartl (inlart), rytypete | GPL-2.0-or-later | `--list-devices` prints 100 |
| asus-legacy-usb | 0/3 | AsusLegacyUSBController | Mola19 | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| asus-monitor | 0/7 | AsusMonitorController | not found in headers | GPL-2.0-or-later | no module host: only `--list-devices` |
| cherry | 25/25 | CherryKeyboardController | Sebastian Kraus | GPL-2.0-or-later | - |
| clevo-lightbar | 1/1 | ClevoLightbarController | Kyle Cascade (kyle@cascade.family) | GPL-2.0-or-later | header: protocol based on tuxedo-drivers |
| coolermaster | 0/37 | CoolerMasterController | Chris M (Dr_No), Morgan Guimard (morg), Fabian R (kderazorback), Daniel Clark (megadjc), Logan Phillips (Eclipse), Tam D (too.manyhobbies), Frans Meulenbroeks, Dracrius, Eric S (edbgon), Nic W (midgetspy) | GPL-2.0-or-later | headers mention CMMonitor, ck550-macos, a Signal keymap (nothing ported) |
| coolermaster-mm712 | 1/1 | CoolerMasterController | Chris M (Dr_No), Frans Meulenbroeks | GPL-2.0-or-later | - |
| cooling-virtual | not in the matrix | own code | freeRGB | MIT OR Apache-2.0 | - |
| corsair-commander-core | 7/7 | CorsairCommanderCoreController | Nikola Jurkovic (jurkovic.nikola) | GPL-2.0-or-later | - |
| corsair-hydro-platinum | 13/13 | CorsairHydroPlatinumController | Kasper, Nikola Jurkovic (jurkovic.nikola) | GPL-2.0-or-later | - |
| corsair-k55-pro-xt | 1/1 | CorsairPeripheralController | not found in headers | GPL-2.0-or-later | - |
| corsair-k65-mini | 1/1 | CorsairPeripheralController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | detect list taken from ckb-next |
| corsair-lighting-node | 7/7 | CorsairLightingNodeController | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | - |
| corsair-link-cooling | not in the matrix | own code | freeRGB | MIT OR Apache-2.0 | - |
| corsair-peripheral | 27/37 | CorsairPeripheralController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | detect list taken from ckb-next |
| corsair-peripheral-v2 | 0/36 | CorsairPeripheralV2Controller | Chris M (Dr_No) | GPL-2.0-or-later | - |
| creative-soundblaster-xg6 | 1/1 | CreativeController | not found in headers | GPL-2.0-or-later | - |
| cryorig-h7-quad-lumi | 1/1 | CryorigH7QuadLumiController | Adam Honse (calcprogrammer1@gmail.com), Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| dark-project | 1/1 | DarkProject | Chris M (DrNo) | GPL-2.0-or-later | - |
| das-keyboard | 0/3 | DasKeyboardController | Frank Niessen (denk_mal) | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| dream-cheeky | 1/1 | DreamCheekyController | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | - |
| drgb | 33/33 | DRGBController | Zhi Yan, Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | table differs from generator output (header line) |
| evga-usb | 0/7 | EVGAUSBController | Chris M (Dr_No), Cooper Knaak, QuickMythril | GPL-2.0-or-later | - |
| evision-keyboard | 13/15 | EVisionKeyboardController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | `--list-devices` prints 15 |
| fnatic-streak | 0/3 | FnaticStreakController | not found in headers | GPL-2.0-or-later | header: based on leddy (nothing ported) |
| gaizonggai | 0/9 | GaiZongGaiKeyboardController | An Yang | GPL-2.0-or-later | - |
| gamesir | 2/2 | GameSirController | Added by OpenRGB Community | GPL-2.0-or-later | - |
| gigabyte-aorus-laptop | 2/4 | GigabyteAorusLaptopController | Morgan Guimard (morg) | GPL-2.0-or-later | `--list-devices` prints 4 |
| gigabyte-aorus-mouse | 1/1 | GigabyteAorusMouseController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| gigabyte-rgbfusion2 | 0/5 | GigabyteRGBFusion2USBController | jackun, megadjc | GPL-2.0-or-later | upstream *_Devices files are GPL-2.0-only (not ported) |
| hp-omen-30l | 1/1 | HPOmen30LController | not found in headers | GPL-2.0-or-later | - |
| hyperx-keyboard | 2/13 | HyperXKeyboardController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | `--list-devices` prints 20 |
| hyperx-microphone-v2 | 1/1 | HyperXMicrophoneV2Controller | Logan Phillips (Eclipse) | GPL-2.0-or-later | - |
| hyperx-mouse | 12/12 | HyperXMouseController | Adam Honse (CalcProgrammer1), Morgan Guimard (morg), Santeri Pikarinen (santeri3700) | GPL-2.0-or-later | `--list-devices` prints 14 |
| instant-mouse | 0/4 | InstantMouseController | Morgan Guimard (morg), shafiahaz2478 | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| intel-arc-a770-le | 1/1 | IntelArcA770LEController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| ionico | 2/2 | IonicoController | Lucas Strafe | GPL-2.0-or-later | - |
| lego-dimensions-toypad | 1/1 | LegoDimensionsToypadBaseController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| lenovo | 14/24 | LenovoControllers | Cooper Hall (geobot19), Wayne Riordan, MX1D | GPL-2.0-or-later | table differs from generator output (generator adds a DEVICES table) |
| lenovo-motherboard-led | 1/1 | LenovoMotherboardController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| lexip-mouse | 0/1 | LexipMouseController | Morgan Guimard (morg) | GPL-2.0-or-later | **usage page and usage are swapped; the device never matches** |
| lianli | 0/9 | LianLiController | Michael Losert, Chris M (Dr_No), Oliver P, Luca Lovisa, Muhamad Visat, Simon McKenna, Will Kennedy, Adam Honse <calcprogrammer1@gmail.com> | GPL-2.0-or-later | UniHub SL files are GPL-2.0-only (not ported) |
| logitech | 11/47 | LogitechController | Eric Samuelson (edbgon), Cheerpipe, Austin B (austinleroy), Edbgon | GPL-2.0-or-later | G933 header: based on work by TheRogueZeta |
| luxafor | 1/1 | LuxaforController | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | - |
| madcatz-cyborg | 1/1 | MadCatzCyborgController | not found in headers | GPL-2.0-or-later | - |
| mountain-keyboard | 0/3 | MountainKeyboardController | Wojciech Lazarski, O'D.Sæzl, Wojciech Lazarski / O'D.Sæzl | GPL-2.0-or-later | Mountain60 files are GPL-2.0-only (not ported) |
| msi-3-zone | 1/1 | MSI3ZoneController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | header credits bparker06/msi-keyboard |
| msi-keyboard | 0/4 | MSIKeyboardController | T-bond, Adam Honse, Elchanan Haas | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| msi-laptop | 0/4 | MSILaptopController | not found in headers | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| msi-monitor72 | 0/2 | MSIMonitorController | Ken Sanislo | GPL-2.0-or-later | no module host: only `--list-devices` |
| msi-motherboard | 0/124 | MSIMotherboardController | T-bond, Adam Honse, thombo | GPL-2.0-or-later | **wrong USB identifiers: `port-msi-devices.mjs` reads usage page and usage of `REGISTER_HID_DETECTOR_PU` as interface and usage page; no real board matches**; MSI 761 (copied from a Signal plugin) is not ported. **Update 2026-12-25:** identifiers fixed earlier; version 0.2.0 accepts 94 of 111 active rows, see its `PROVENANCE.md` |
| msi-optix | 1/1 | MSIOptixController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| n5312a | 1/1 | N5312AController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| nollie | 10/16 | NollieController | Name (cnn1236661), Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| nvidia-esa | 1/1 | NvidiaESAController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| nzxt-hue1 | 0/1 | NZXTHue1Controller | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | no module host: only `--list-devices` |
| nzxt-hue2 | 21/21 | NZXTHue2Controller | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | - |
| nzxt-mouse | 1/1 | NZXTMouseController | Adam Honse (calcprogrammer1@gmail.com) | GPL-2.0-or-later | - |
| patriot-viper-mouse | 1/1 | PatriotViperMouseController | mi4code | GPL-2.0-or-later | - |
| redragon-mouse | 11/11 | RedragonController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| roccat | 0/28 | RoccatController | Morgan Guimard (morg) | GPL-2.0-or-later | - |
| roccat-burst-core | 1/1 | RoccatController | not found in headers | GPL-2.0-or-later | - |
| roccat-burst-pro-air | 1/1 | RoccatController | Morgan Guimard (morg), Flora Aubry, Thibaud M (enlight3d), Plunti, Garrett Denham (GardenOfWyers), Mola19, Gustash | GPL-2.0-or-later | - |
| roccat-elo | 0/1 | RoccatController | Flora Aubry | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-horde-aimo | 0/1 | RoccatController | Morgan Guimard (morg) | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-kone-aimo | 0/2 | RoccatController | Thibaud M (enlight3d) | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-kone-pro | 0/1 | RoccatController | Garrett Denham (GardenOfWyers) | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-kone-pro-air | 0/2 | RoccatController | Plunti | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-kone-xp | 0/1 | RoccatController | Mola19 | GPL-2.0-or-later | no module host: only `--list-devices` |
| roccat-sense-aimo | 0/2 | RoccatController | Mola19 | GPL-2.0-or-later | no module host: only `--list-devices` |
| royuan-keyboard | 0/5 | RoyuanKeyboardController | Titan | GPL-2.0-or-later | - |
| sayo-device | 1/1 | SayoDeviceController | Richard Harris | GPL-2.0-or-later | - |
| sinowealth | 0/11 | SinowealthController | Niels Westphal (crashniels), Matt Silva (thesilvanator), chrabonszcz, Rodrigo Tavares | GPL-2.0-or-later | several upstream keyboard files have no SPDX line (not ported) |
| skydimo-hid | 1/1 | SkydimoHIDController | Bartholomew Ho <qiangqiang101@hotmail.com> | GPL-2.0-or-later | - |
| sony-gamepad | 0/5 | SonyGamepadController | Pol Rius (alpemwarrior), Flora Aubry, Yoan Berthelot | GPL-2.0-or-later | no module host: only `--list-devices`; table differs from generator output (header line) |
| steelseries | 76/76 (62/76 since 2026-12-23) | SteelSeriesController | B Horn (bahorn), Bobby Quantum (BobbyQuantum), Ensar S (esensar), Clari (clari7744) & JAO1988 (JAO1988), Edbgon, Chris M (Dr_No), Paul K. Gerke, Tomasz Gorczyca (eldiablo123), Morgan Guimard, E Karlsson (pilophae), A Ingram (Woodsy900), David Lee (RAMChYLD), Eric Samuelson (edbgon), Filipe S. (filipesn) | GPL-2.0-or-later | **Apex path came from a SignalRGB-based driver, removed 2026-12-23; also ApexCtl and rivalcfg references** |
| tecknet | 1/1 | TecknetController | Chris M (Dr_No) | GPL-2.0-or-later | - |
| thermaltake-poseidon-z-rgb | 1/1 | ThermaltakePoseidonZRGBController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | - |
| thermaltake-riing | 51/51 | ThermaltakeRiingController | Adam Honse (CalcProgrammer1), Chris M (Dr_No), Sam B (4rcheria) | GPL-2.0-or-later | - |
| thingm-blink | 1/1 | ThingMController | Eric S (edbgon) | GPL-2.0-or-later | - |
| turtle-beach-kp7 | 0/1 | TurtleBeachKP7Controller | Joe Peterson (joevpeterson@gmail.com) | GPL-2.0-or-later | no module host: only `--list-devices` |
| xpg-summoner-keyboard | 1/1 | XPGSummonerKeyboardController | not found in headers | GPL-2.0-or-later | - |
| zalman-z-sync | 0/1 | ZalmanZSyncController | Adam Honse (CalcProgrammer1) | GPL-2.0-or-later | no module host: only `--list-devices`; header: based on the Corsair Lighting Node controller |
