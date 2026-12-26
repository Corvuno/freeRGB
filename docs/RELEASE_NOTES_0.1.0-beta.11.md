# freeRGB 0.1.0-beta.11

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
[0.1.0-beta.10](https://github.com/leotrax3d/freeRGB/blob/main/docs/RELEASE_NOTES_0.1.0-beta.10.md). It fixes what the first test on a real
Windows PC found.

## Updating

- **Windows, from beta.9 or beta.10:** the app offers this version by itself. If that does
  not work, run the installer below over the existing installation.
- **Windows, from beta.5 to beta.8:** run the installer below once by hand.
- **Linux:** run the [install command](https://github.com/leotrax3d/freeRGB#install) again
  or install the new package.

Profiles and settings are kept. The Windows setup is about 50 MB.

## Fixed

- **Windows setup:** "Open freeRGB" opens the app, or says why it could not. The PawnIO
  driver no longer opens its own window.
- **Motherboard fans on Windows** are listed on the Cooling page with speed and power. If
  there are none, the page says why and offers to set them up.
- **Fan control on more motherboards:** beta.10 refused boards whose chip cannot confirm a
  setting.
- **Fan curves:** points are easy to grab and no longer get stuck.
- **Linux:** the app no longer crashes at the start where `libxkbcommon-x11` is missing.
- Many smaller faults in effects, settings, setup and network lamps.

## New

- **First start:** a short setup finds your devices, installs their modules and tests the
  light. A tour then shows the app.
- **Lighting page:** devices are drawn to scale, with their LEDs. The app explains less and
  the device list is shorter.
- **Match colours** of different devices, so that white looks the same everywhere.
- **Save all settings** to one file and load them again, also on another computer.
- **Report a problem:** collects the details, removes personal data and shows everything
  first. Nothing is sent by itself.
- **Less memory on Windows:** the window no longer loads the graphics driver.
- **Linux:** one command installs and updates freeRGB. A Flatpak follows shortly after
  the release.

Motherboard fans and sensors, including the PawnIO driver, are now preselected when you
install on a desktop PC. The setup says so on its first page, and you can switch it off
there. Laptops are left out.

## Hardware modules

They are downloaded in the app and get their own updates. Some new modules need beta.11.
Almost all of them were tested in simulation only.

## Known gaps

- These fixes ran on virtual machines, not yet on a real PC with fans and devices.
- The automatic update inside the app has never run as a whole.
- The protection against freezes does not detect freezes later than a few minutes after
  the start.
- Most translations are machine-made.
- The Windows installer is not signed, so SmartScreen may warn.
