# freeRGB 0.1.0-beta.10

> [!WARNING]
> **Test version. For testing only, and at your own risk.**
>
> - freeRGB is unfinished beta software. Do not rely on it for a computer you need.
> - Most of it was tested **only in simulation, not on real hardware**.
> - An earlier beta froze a laptop at startup. The cause is not proven, and the
>   protection added since then was not tested on a real computer.
> - Fan and pump control can overheat or damage hardware if something goes wrong.
> - There is no warranty. Save your work and make a backup before you install it.

Beta on top of
[0.1.0-beta.9](https://github.com/leotrax3d/freeRGB/blob/main/docs/RELEASE_NOTES_0.1.0-beta.9.md).

## Updating

- **From beta.9:** the app offers this version by itself on Windows. This is the first
  automatic update with the new release key. If it does not work, run the installer
  below over the existing installation.
- **From beta.5 to beta.8:** download the installer below and run it once by hand. Those
  versions only trust the old release key.
- **Linux:** install the new package; there is no automatic update.

Profiles and settings are kept.

## Highlights since beta.9

- **Setup and app start on every Windows PC.** beta.9 needed the Visual C++ runtime and
  stopped with "VCRUNTIME140.dll is missing" where it was not installed.
- **Linux:** the app starts the background service itself. beta.9 only opened the window,
  without any devices or lighting. Starting at login can be switched on in the settings.
- **Linux device access:** if a supported device is connected but may not be used, the app
  says so and offers to install the needed rule after showing it.
- **Smaller download:** the Windows installer has about 40 MB instead of 126 MB.
- **Reworked interface:** a calmer lighting page with recognisable devices, and a tooltip on
  every icon button. Safety texts and warnings stay visible.
- **New effect previews:** every effect plays on a small LED matrix.
- **Clear layout page:** devices no longer cover each other, and "Arrange automatically"
  gives each one its own place. Arrow keys move and resize a device.
- If the background service is not running, the app says so and what to do, instead of
  claiming that no devices were found.
- Deleting a profile, a layout or an installed effect asks once more.
- **App updates** are found however many hardware modules are published. beta.9 would stop
  finding them once there are several hundred module files.
- **Setup:** the back button has a tooltip, and clicking the terms text ticks its box.

## Hardware modules

Modules are downloaded separately in the app and get their own updates, also in beta.9.
The Windows modules no longer need the Visual C++ runtime either; if one of them does not
start, update it in the app.
Module support was added or extended for Wooting, Cooler Master, Lian Li, Nollie, ASUS,
Lenovo Legion, Corsair and Sony devices, among others. A module appears in the app once it
has been checked and published. All of this is simulated only.

## Known gaps

- Nothing in this version was tried on a real PC with real devices.
- Installing over beta.9 is tested automatically with simulated devices. The automatic
  update inside the app has never run as a whole.
- The protection against freezes does not detect freezes later than a few minutes after
  the start.
- On Linux, the password prompt for device access and starting at login were not tried on a
  real desktop.
- Translations are machine-made.
- The Windows installer has no Authenticode signature, so SmartScreen may warn.
- The gaps listed for beta.9 still apply.
