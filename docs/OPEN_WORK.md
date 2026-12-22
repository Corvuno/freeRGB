# Open work (2026-12-22)

What is left, carried over from the [November list](archive/OPEN_WORK_2026-11-09.md)
after removing finished items and everything specific to the deleted Tauri client.
Reported bugs are tracked in the [GitHub issues](https://github.com/leotrax3d/freeRGB/issues).

## Native GUI

| Item | Notes |
|---|---|
| Translate the remaining pages | Only navigation, page titles, marketplace and setup use the catalogs; see [I18N.md](I18N.md) |
| Language switch in the settings | Today only the system language or `FREERGB_LANG` |
| Fonts for CJK, Arabic, Hebrew, Persian, Urdu, Thai and Indic scripts | The catalogs exist but are not offered |
| Fan identification step in the setup wizard | Not ported from the Tauri client; headers are identified under Cooling → Channel bindings |
| Accessibility and visual pass on a real desktop | Keyboard, screen reader, empty/error/loading states |

## Other software

| Item | Notes |
|---|---|
| OpenRGB coverage | Goal is 100 % ([PARITY_EXPANSION_PLAN.md](PARITY_EXPANSION_PLAN.md)); current gaps in [OPENRGB_BACKLOG.md](OPENRGB_BACKLOG.md) |
| Module provenance (FR-010 / D3) | Rewrite or remove files with unclear origin, see [MODULE_PROVENANCE_GAPS.md](legal/MODULE_PROVENANCE_GAPS.md) |
| Translated user guide | Stopped by the owner on 2026-11-08; no files were produced |
| Human review of translations | All catalogs except English contain unreviewed machine translation |

## Owner decisions

| Item | Details |
|---|---|
| Signed module catalog and signed releases | Need the release key, see [UPDATES.md](UPDATES.md) and [HARDWARE_MODULES.md](HARDWARE_MODULES.md) |
| Windows SMBus driver | [MAINBOARD_SMBUS_DRIVER_DECISION.md](MAINBOARD_SMBUS_DRIVER_DECISION.md) |
| Authenticode signing | Windows code signing certificate |
| Legal and insurance review, Appwrite changes | [RELEASE_FIX_PLAN.md](legal/RELEASE_FIX_PLAN.md), [OWNER_DECISIONS.md](legal/OWNER_DECISIONS.md) |

## Needs real hardware

Fan-control steps are in [07-hardware-acceptance.md](promts/fancontrol/07-hardware-acceptance.md).

- Fan control: R5 fine sweep, R5b and R5c re-tests, blocks B–G; service, boot and
  driver-hang recovery; cooling plugin on iCUE LINK; NVML, ADLX and other sensors.
- Lighting: long run with several devices, ASUS header colour and fallback, Gigabyte
  Fusion 2 5711/8950/a100, the first Razer module.
- Input: keyboard typing, foreground profiles, macro output, hotkeys, per-device triggers.
- Installation: clean machine, UAC and reboot, upgrade, uninstall, rollback and
  cross-version update.
- Linux: devices, audio, screen, input and packages.
