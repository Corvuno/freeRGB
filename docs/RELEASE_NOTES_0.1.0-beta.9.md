# freeRGB 0.1.0-beta.9

> [!WARNING]
> **Test version. For testing only, and at your own risk.**
>
> - freeRGB is unfinished beta software. Do not rely on it for a computer you need.
> - Most of it was tested **only in simulation, not on real hardware**.
> - An earlier beta froze a laptop at startup. The cause is not proven, and the
>   protection added here was not tested on a real computer.
> - Fan and pump control can overheat or damage hardware if something goes wrong.
> - There is no warranty. Save your work and make a backup before you install it.

Beta on top of [0.1.0-beta.8](https://github.com/leotrax3d/freeRGB/blob/main/docs/RELEASE_NOTES_0.1.0-beta.8.md).

## Install this version by hand once

**freeRGB 0.1.0-beta.5 to 0.1.0-beta.8 cannot update to this version by themselves.**
Download the installer below and run it over the existing installation; profiles are
kept. The release key had to be replaced because the old one was lost, and those
versions only trust the old key. Automatic updates work again from beta.9 on.

## Protection against freezes at startup

One laptop froze after sign-in with an earlier beta that had motherboard support
installed. The cause is **not proven**, and the freeze was not reproduced. This
version therefore limits what freeRGB does at startup:

- **Laptops, tablets and unknown computer types:** no motherboard access any more.
  Setup removes an existing motherboard service there, or disables it.
- **Other PCs:** motherboard support is no longer preselected in Setup. Its service
  waits until 90 seconds after boot.
- On Windows the background service starts 45 seconds after sign-in, so lighting
  comes on later than before.
- **If Windows goes down shortly after a start,** motherboard access stays off until
  Setup runs again. After two such starts in a row, all hardware access stays off
  until you allow it again in the window. A power cut in the first minutes counts too.

## Highlights since beta.8

- **New user interface,** light and dark, now the default. It covers lighting, devices,
  profiles, cooling, monitoring, macros, the marketplace and settings. The previous one
  is still included and starts with `freergb-gui --legacy`.
- **New Setup window** to install, update, repair and remove freeRGB. An update keeps the
  chosen folder, and a failed update restores the previous version. If the motherboard
  service cannot be removed normally, removal works after a restart or in safe mode.
- **Network lights:** WLED, LIFX, Yeelight, and strips over E1.31 or DDP. Only addresses
  you enter yourself are contacted.
- **Import from FanControl:** its settings can become a new cooling profile. You confirm
  every fan, and nothing runs until you activate the profile.
- **Fan curves** can be rounded, and the background service follows the same curve.
- **GPU temperatures** are read directly from the NVIDIA driver and, on Windows, the AMD
  driver, so curves and manual GPU fan speeds can use them.
- **Devices:** rotate and mirror them and save named layouts. Devices that were never
  tried on real hardware are marked as such.
- **OpenRGB, off by default:** freeRGB can drive devices through a running OpenRGB,
  including graphics cards and RAM. Programs written for OpenRGB can control freeRGB's
  devices; this has no switch in the window yet, and it has no password, so any program
  on the computer can change the lights while it is on.
- **Signed releases.** A release now goes public only after the updater's own check
  has accepted the installer signature.
- **Linux packages:** `.deb` and AppImage, for Ubuntu 24.04, Debian 13 or newer.
- **Different effects per device or zone.** The preview shows the colours the LEDs
  really get.
- **31 effects built in** instead of 3; they work offline. Three of them react to sound,
  the screen or temperatures. Before you add one, the marketplace shows what it reads.
- Fixed a likely crash of the background service on Windows when sound capture started a
  second time.
- **Fan guard:** an independent process hands Linux hwmon and GPU fans back when the
  background service crashes or hangs. SIGTERM now also returns them. Assigning GPU
  fans through the local API works again.
- **Application rules and global shortcuts** run in the background service, so they
  keep working when the window is closed. Both are off by default. New on Linux with
  X11; Wayland is not supported.
- `freergb stop-installed-daemon` no longer reports a stopped service as still running when the user
  cannot write to the installation directory.
- **Screen lighting:** choose the monitor and region, ignore black bars, and use less
  processor time while the picture stands still.
- **Hardware modules:** many modules that never answered or looked for the wrong
  device or sent wrong data were fixed, and Razer keyboards, older ASUS Aura mice and
  several HyperX, Roccat and other devices were added. The
  compatibility list now counts only devices the modules really accept.

## Known gaps

- The new interface was not tried on a real PC with real devices. Its translations are
  machine-made.
- The new Setup was tested on a Windows test machine only, without the motherboard driver
  and not in safe mode.
- Network lights and the FanControl import were not tried with a real light, a real
  user's file or real fans. The effects for sound, screen and temperatures were tested
  with simulated input only.
- Reading GPU temperatures was tested in simulation only.
- The protection against freezes was not tested on real hardware. Freezes later than
  a few minutes after the start are not detected.
- Hardware modules cannot be downloaded in the app yet; their signed catalog is not
  published.
- Driving devices through OpenRGB was tested against a simulated server only, and the new Windows
  screen capture has not been run on a real desktop.
- The fan guard was tested with simulated fans on Linux only, not with real fans, a
  BIOS or a GPU driver, and not on Windows. It does not cover Windows motherboard
  channels, cooling plugins or the iCUE LINK hub.
- Application rules and shortcuts were not tested on a real Windows or Linux desktop.
- The Windows installer has no Authenticode signature, so SmartScreen may warn.
- Installing over beta.7 is tested automatically with simulated devices, not on a real
  computer. The automatic update from beta.9 to a later version has not run yet.
