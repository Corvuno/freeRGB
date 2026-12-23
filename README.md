<p align="center">
  <img src="assets/brand/github-banner.svg" alt="freeRGB: Open-source RGB control for Windows and Linux" width="100%">
</p>
 
<p align="center">
  Beta software for RGB control on Windows and Linux. Built with Rust and egui.
</p>

<p align="center">
  <a href="https://github.com/leotrax3d/freeRGB/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/leotrax3d/freeRGB/ci.yml?style=flat-square&label=CI" alt="CI"></a>
  <a href="docs/RELEASE_NOTES_0.1.0-beta.9.md"><img src="https://img.shields.io/badge/status-beta-orange?style=flat-square" alt="Beta"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux-lightgrey?style=flat-square" alt="Windows and Linux">
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green?style=flat-square" alt="MIT or Apache-2.0"></a>
  <a href="scripts/update-code-metrics.py"><img src="assets/badges/code-lines.svg" alt="Lines of code"></a>
</p>

<p align="center">
  <a href="https://github.com/leotrax3d/freeRGB/releases">Downloads</a> ·
  <a href="#gallery">Gallery</a> ·
  <a href="docs/INSTALL.md">Installation</a> ·
  <a href="https://github.com/leotrax3d/freeRGB/issues">Issues</a>
</p>

> Public beta, mostly untested on real hardware. Only a few devices have been
> verified on physical hardware (see [Device support](#device-support)). Most
> supported devices are covered by simulated tests only. Fan and pump control can
> overheat or damage a PC if it is set up wrongly. Read the [safety notes](#safety)
> before you enable it.

## Features

- Lighting: 11 built-in effects, audio-reactive lighting, screen ambience and a custom layer editor.
- Layout: arrange devices on a shared effect canvas with per-device brightness.
- Profiles and macros: save lighting configurations and automate effects, delays and repeats.
- Monitoring: temperature/RPM history, warning rules and diagnostic exports.
- Effects and integrations: sandboxed Rust effect packages, device plugins and a local JSON-RPC API.

The background engine keeps running when the GUI closes. Lighting needs no cloud
account or vendor application. Windows capture and input features do not yet
have full Linux parity.

## Gallery

[![Lighting](docs/screenshots/lighting.png)](docs/screenshots/lighting.png)

| Layout | Effect marketplace |
| --- | --- |
| [![Layout](docs/screenshots/layout.png)](docs/screenshots/layout.png) | [![Effect marketplace](docs/screenshots/marketplace.png)](docs/screenshots/marketplace.png) |

| Monitoring | Cooling |
| --- | --- |
| [![Monitoring](docs/screenshots/monitoring.png)](docs/screenshots/monitoring.png) | [![Cooling](docs/screenshots/cooling.png)](docs/screenshots/cooling.png) |

<details>
<summary>Profiles, macros, devices and settings</summary>

| Profiles | Macros |
| --- | --- |
| [![Profiles](docs/screenshots/profiles.png)](docs/screenshots/profiles.png) | [![Macros](docs/screenshots/macros.png)](docs/screenshots/macros.png) |

| Devices | Settings |
| --- | --- |
| [![Devices](docs/screenshots/devices.png)](docs/screenshots/devices.png) | [![Settings](docs/screenshots/settings.png)](docs/screenshots/settings.png) |

| Mainboard RGB headers | Lighting (German) |
| --- | --- |
| [![Headers](docs/screenshots/headers.png)](docs/screenshots/headers.png) | [![Lighting in German](docs/screenshots/lighting-de.png)](docs/screenshots/lighting-de.png) |

Screenshots come from the native GUI against a virtual device
(`scripts/capture-native-screenshots.sh`); the UI currently ships a dark theme only.

</details>

## Installation

Windows installers for the beta releases are listed under
[Releases](https://github.com/leotrax3d/freeRGB/releases). They are unsigned, so
Windows may show a publisher or SmartScreen warning. Linux releases ship a `.deb`
(udev rules + systemd user service) and an AppImage; Linux hardware support is untested. The packages need Ubuntu 24.04, Debian 13 or newer (glibc 2.39).

See the [installation guide](docs/INSTALL.md) for dependencies, permissions and
uninstallation, and [updates](docs/UPDATES.md) for checksum verification and upgrades.

### Build from source

Requires [Rust](https://rustup.rs/). The tested toolchain is pinned
to Rust 1.99.1. Install the
[platform dependencies](docs/INSTALL.md) first. Windows requires MSVC and Visual Studio C++ Build Tools.

```bash
git clone https://github.com/leotrax3d/freeRGB.git
cd FreeRGB
cargo build --workspace --release --locked
```

On Windows, launch after the build:

```powershell
./target/release/freergb-launcher.exe
```

For Linux builds, udev rules and the systemd user service, see
[INSTALL.md](docs/INSTALL.md). Use launcher flag `--daemon-only` for background
operation.

### Try without hardware

To test the app with the real engine and a virtual device, start:

```bash
cargo run --release --locked -p freergb-daemon --bin freergbd -- --no-hardware --no-state --virtual-device
```

Then run `cargo run --release --locked -p freergb-gui-slint`.

## Device support

| Device or integration | Status | Scope |
| --- | --- | --- |
| Corsair K70 CORE RGB (`1b1c:1bfd`) | Validated | Per-key RGB; ISO/ANSI mapping |
| Corsair iCUE LINK System Hub (`1b1c:0c3f`) | Experimental, opt-in | Selected RX/LX fan, Titan RX AIO head and LCD-ring lighting; RPM watchdog |
| Motherboard RGB: ASUS Aura USB, Gigabyte RGB Fusion 2 USB, ASRock Polychrome USB | Supported, auto-detected | Per-header ARGB LED counts/names in the GUI; mock-tested only, see [Motherboard RGB](docs/MAINBOARD_RGB.md#hardware-validation) |
| Motherboard fan control (Windows) | Supported with mainboard components | Up to 16 live channels, curves/fixed speed, stop all, resume after restart; watchdog and floor policies depend on backend and unrestricted settings; fault handling depends on the support tier (a verified channel may hold 100% and keep its reservation, lower tiers attempt firmware return), see [cooling safety](docs/COOLING_SAFETY.md) |
| Motherboard fan control (Linux) | Supported via kernel hwmon (nct6775, it87, nct6683, f71882fg, …) | All headers the kernel exposes; fixed speed or curves on any hwmon temperature; 40% floor in normal mode, firmware-return attempts on release/pause/shutdown/fault and restart recovery after a crash; synthetic tests only, see [Linux fans](docs/COOLING_LINUX_HWMON.md) |
| Other identified devices | Discovery only | Detection does not imply control support |

The [OpenRGB compatibility matrix](docs/OPENRGB_COMPATIBILITY.md) lists every
OpenRGB device family and its status in freeRGB (hardware-verified, implemented
with simulated tests, blocked or not implemented). "Implemented" does not mean
tested on the real device.

AIO LCD display content and DDR5 RGB control are not supported.
The LINK hub requires daemon flag `--enable-link-hub`.
See [Devices](docs/DEVICES.md), [Protocols](docs/PROTOCOLS.md) and
[Motherboard support](docs/MAINBOARD_SUPPORT.md) for exact models and limitations.

## Safety

- Close competing RGB controllers before accessing physical devices.
- Cooling requires separate consent and channel identification. Read
  [cooling safety](docs/COOLING_SAFETY.md) before enabling it.
- Unsupported devices have no write adapter. No firmware or flash writes.
- Device-process plugins run trusted native code; unlike effect packages, they are not sandboxed.
- freeRGB is provided as is, without warranty (see the licence texts). You use it,
  and enable fan control in particular, at your own risk.
- Draft disclaimer texts (EN/DE, not yet reviewed by a lawyer): [safety and liability texts](docs/legal/SAFETY_LIABILITY_TEXTS.md).

The control API uses a local named pipe or Unix socket. See
[Security](docs/SECURITY.md) for access and trust boundaries, and the
[beta audit](docs/BETA_READINESS_AUDIT.md) for validation results and open release gates.

## Privacy

freeRGB works offline by default and needs no account. Online effect ratings and
reports are optional and off by default. Downloads of effects, hardware modules
and updates come from GitHub. [docs/PRIVACY.md](docs/PRIVACY.md) has the details;
it is a draft that has not been legally reviewed.

## Documentation

| Topic | Links |
| --- | --- |
| Setup | [Installation](docs/INSTALL.md) · [Updates](docs/UPDATES.md) |
| Effects and automation | [Marketplace](docs/EFFECT_MARKETPLACE.md) · [Macros](docs/MACROS.md) · [Application profiles](docs/APPLICATION_PROFILES.md) |
| Sensors and cooling | [Monitoring](docs/MONITORING.md) · [Custom sensors](docs/CUSTOM_SENSORS.md) · [Cooling safety](docs/COOLING_SAFETY.md) |
| Development | [Architecture](docs/ARCHITECTURE.md) · [Local API](docs/LOCAL_API.md) · [Plugins](docs/PLUGIN_SYSTEM.md) · [Testing](docs/TESTING.md) |

## Contributing

[Report bugs](https://github.com/leotrax3d/freeRGB/issues) with the version, platform,
device IDs, reproduction steps and redacted diagnostics. Device-support contributions
need protocol evidence and simulator tests. To port another OpenRGB device family,
start with the [porting guide](docs/OPENRGB_PORTING.md).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```


<details>
<summary>Roadmap</summary>

<!-- progress:start -->
**Delivery checklist: 51.2% complete — 21 of 41 milestones; 20 remaining.**

[View completed and remaining work](docs/STATUS.md). Automatically calculated from the delivery checklist; milestones are equally weighted, not an estimate of effort or release readiness.
<!-- progress:end -->

[Product plan](docs/PRODUCT_PLAN.md) · [Integration checklist](docs/INTEGRATION_CHECKLIST.md)

</details>

## License

The core application is dual-licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE).
Downloadable [hardware modules](modules) have separate licenses. Modules ported
from OpenRGB are GPL-2.0-or-later; `razer-chroma` is one, see its
[provenance](modules/razer-chroma/PROVENANCE.md). Vendored dependencies keep their
own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

freeRGB is not affiliated with hardware vendors or other RGB software projects.
