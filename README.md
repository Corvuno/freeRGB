<p align="center">
  <img src="assets/brand/github-banner.svg" alt="freeRGB: Open-source RGB control for Windows and Linux" width="100%">
</p>
 
<p align="center">
  RGB lighting, fan control and monitoring for Windows and Linux.<br>
  One open-source app, written in Rust. No account, no vendor software.
</p>

<p align="center">
  <a href="https://github.com/leotrax3d/freeRGB/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/leotrax3d/freeRGB/ci.yml?style=flat-square&label=CI" alt="CI"></a>
  <a href="docs/RELEASE_NOTES_0.1.0-beta.11.md"><img src="https://img.shields.io/badge/status-beta-orange?style=flat-square" alt="Beta"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux-lightgrey?style=flat-square" alt="Windows and Linux">
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green?style=flat-square" alt="MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://github.com/leotrax3d/freeRGB/releases"><b>Download</b></a> ·
  <a href="docs/INSTALL.md">Installation</a> ·
  <a href="#device-support">Devices</a> ·
  <a href="#safety">Safety</a> ·
  <a href="https://github.com/leotrax3d/freeRGB/issues">Report a problem</a>
</p>

> [!WARNING]
> **freeRGB is a beta and is for testing only so far. Use it at your own risk.**
> Most of it has never run on real hardware. Fan and pump control can overheat or
> damage a PC if set up wrongly, and one earlier beta froze a laptop after sign-in.
> Read [Safety](#safety) before you install.

[![Lighting page of freeRGB](docs/screenshots/lighting.png)](docs/screenshots/lighting.png)

| Devices | Cooling |
| --- | --- |
| [![Devices](docs/screenshots/devices.png)](docs/screenshots/devices.png) | [![Cooling](docs/screenshots/cooling.png)](docs/screenshots/cooling.png) |

<details>
<summary>More screenshots</summary>

| Layout | Monitoring |
| --- | --- |
| [![Layout](docs/screenshots/layout.png)](docs/screenshots/layout.png) | [![Monitoring](docs/screenshots/monitoring.png)](docs/screenshots/monitoring.png) |

| Marketplace | Profiles |
| --- | --- |
| [![Marketplace](docs/screenshots/marketplace.png)](docs/screenshots/marketplace.png) | [![Profiles](docs/screenshots/profiles.png)](docs/screenshots/profiles.png) |

| Macros | Settings |
| --- | --- |
| [![Macros](docs/screenshots/macros.png)](docs/screenshots/macros.png) | [![Settings](docs/screenshots/settings.png)](docs/screenshots/settings.png) |

</details>

<sub>Screenshots show the app with simulated devices, fans and sensor readings. They show the look of the next version; beta.11 looks a little different.</sub>

## What it does

- **Lighting:** 31 effects that work offline, including ones that react to sound,
  the screen or temperatures. A different effect per device or zone, a layer editor
  and a shared canvas for arranging your devices.
- **Cooling:** name your fans and pick a ready-made or your own curve, GPU temperatures and import of
  [FanControl](docs/LOCAL_API.md#fancontrol-import) settings.
- **Network lights:** [WLED, LIFX, Yeelight, E1.31 and DDP](docs/NETWORK_LEDS.md).
- **Automation:** profiles, macros, application rules and global shortcuts.
- **Monitoring:** temperature and RPM history with warnings.
- **Works with OpenRGB:** can [drive devices through a running OpenRGB](docs/OPENRGB_CLIENT.md)
  and [accept programs written for it](docs/OPENRGB_SERVER.md). Both are off by default.

The interface speaks 50 languages (most translated by machine). The service keeps running when the window is closed. Windows and Linux do not have
full parity yet; global shortcuts and application rules need X11 on Linux.

**Memory use:** on one Windows desktop PC, beta.10 took about 134 MiB for the open
window and about 103 MiB for everything in the background, including motherboard
sensors. beta.11 needs far less for the window
([measurements and their limits](docs/PERFORMANCE.md)).

## Install

On Linux, one command installs or updates it (also in fish):

```sh
curl -fsSL https://raw.githubusercontent.com/leotrax3d/freeRGB/main/scripts/install-linux.sh | sh
```

Get the installer (Windows) or the `.deb` / AppImage (Linux, Ubuntu 24.04,
Debian 13 or newer) from [Releases](https://github.com/leotrax3d/freeRGB/releases).
On Linux, open freeRGB and it starts its background service itself; if Linux does not
let it use your devices yet, it offers to set that up.

- The Windows setup is about 50 MB.
- **Coming from beta.5 to beta.8?** Run the new installer once by hand over the old
  version. Your profiles are kept; automatic updates work again afterwards.
- The Windows installer is not signed yet, so SmartScreen may warn you.

Details: [installation](docs/INSTALL.md) · [updates and checksums](docs/UPDATES.md).

## Device support

| Status | What it means |
| --- | --- |
| **Tested on real hardware** | Corsair K70 CORE RGB, and selected Corsair iCUE LINK parts (experimental, opt-in) |
| **Built in, simulated tests only** | Mainboard RGB headers (ASUS, Gigabyte, ASRock), mainboard fans, network lights |
| **Hardware modules, downloaded in the app** | 717 entries of the compatibility list, simulated tests only |
| **Only through OpenRGB** | RAM and graphics card lighting |

The [compatibility matrix](docs/OPENRGB_COMPATIBILITY.md) lists every OpenRGB
device and its state in freeRGB: 930 of 2142 entries are implemented so far,
mostly as modules. "Implemented" does not mean tested on the real device.
AIO display content is not supported. Exact models and limits:
[devices](docs/DEVICES.md) · [mainboards](docs/MAINBOARD_SUPPORT.md).

## Safety

- **Testing only, at your own risk.** freeRGB comes without any warranty (see the
  licences).
- **Fan control** needs separate consent and channel identification. Read
  [cooling safety](docs/COOLING_SAFETY.md) first.
- **Freeze on one laptop:** the cause is not proven. freeRGB now does less at startup
  and keeps away from laptop mainboards, but this is untested on real hardware. See the
  [startup protection](docs/COOLING_SAFETY.md#never-freeze-the-computer-on-every-start).
- Close other RGB software before using physical devices.
- Unknown devices are never written to. No firmware or flash writes.
- Device plugins run native code and are not sandboxed; effect packages are.

More: [security](docs/SECURITY.md) · [privacy](docs/PRIVACY.md) (draft) ·
[safety and liability texts](docs/legal/SAFETY_LIABILITY_TEXTS.md) (draft, not
reviewed by a lawyer). freeRGB works offline by default.

## Build from source

Needs [Rust](https://rustup.rs/) (version pinned in `rust-toolchain.toml`) and the
[platform dependencies](docs/INSTALL.md).

```bash
git clone https://github.com/leotrax3d/freeRGB.git
cd freeRGB
cargo build --workspace --release --locked
```

To try it without touching any hardware, run these in two terminals:

```bash
cargo run --release --locked -p freergb-daemon --bin freergbd -- --no-hardware --no-state --virtual-device
cargo run --release --locked -p freergb-gui-slint
```

## Star History

<a href="https://www.star-history.com/?repos=leotrax3d%2Ffreergb&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=leotrax3d/freergb&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=leotrax3d/freergb&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=leotrax3d/freergb&type=date&legend=top-left" />
 </picture>
</a>

## Contributing

[Bug reports](https://github.com/leotrax3d/freeRGB/issues) help most right now,
especially from real hardware: include version, system, device IDs and steps.
Code for a new device needs protocol evidence and simulator tests; see the
[porting guide](docs/OPENRGB_PORTING.md).

Developer docs: [architecture](docs/ARCHITECTURE.md) · [local API](docs/LOCAL_API.md) ·
[plugins](docs/PLUGIN_SYSTEM.md) · [testing](docs/TESTING.md) ·
[delivery status](docs/STATUS.md)


## License

The core application is dual-licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE).
Downloadable [hardware modules](modules) have separate licenses. Modules ported
from OpenRGB are GPL-2.0-or-later; `razer-chroma` is one, see its
[provenance](modules/razer-chroma/PROVENANCE.md). Vendored dependencies keep their
own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

freeRGB is not affiliated with hardware vendors or other RGB software projects.
