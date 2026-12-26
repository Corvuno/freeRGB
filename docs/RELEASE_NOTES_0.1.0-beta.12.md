# freeRGB 0.1.0-beta.12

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
[0.1.0-beta.11](https://github.com/leotrax3d/freeRGB/blob/main/docs/RELEASE_NOTES_0.1.0-beta.11.md). It makes fans and
lighting much easier to use.

## Updating

- **Windows, from beta.9 or later:** the app offers this version by itself. If that does
  not work, run the installer below over the existing installation.
- **Windows, from beta.5 to beta.8:** run the installer below once by hand.
- **Linux:** run the [install command](https://github.com/leotrax3d/freeRGB#install) again
  or install the new package.

Profiles and settings are kept. The Windows setup is about 50 MB.

## Fans

- **Name your fans at the first start.** freeRGB can spin up one fan at a time, so you see
  which one it is. If you already use freeRGB, it asks once after the update.
- **Simple Cooling page:** it shows only your named fans, each with Automatic, Quiet,
  Balanced, Strong or your own curve, and one switch for all of them. The previous page is
  behind the wrench.
- **Missing fans on Windows:** a single impossible sensor value no longer hides all fans.
- **Fan control on Windows** no longer stays locked after "Spin faster", and "Motherboard
  fans do not answer" no longer appears only because two parts of freeRGB asked at once.
- **Missing fans on Linux:** "Set up" loads the driver for the fan chip and keeps it for
  every start. If the BIOS reserves the chip, the page says so. Tested only with simulated
  hardware.

## Lighting and profiles

- Eight colours and "Save profile" stand right next to the effect. The colour stays when
  you change the effect.
- Choosing an effect or a profile switches the light on. A click on a device opens its
  lighting.
- Profiles show whether they are active or changed.
- **Switch by program:** pick the program from a list. This now also works on KDE Plasma
  with Wayland.
- Devices and the layout panel are drawn as pixels, like the effects.

## Also new

- **Windows setup:** a slow first start is no longer reported as failed.
- An effect picked in the setup now also reaches devices that had an effect of their own.
- **Small screens:** the window fills the screen when it would not fit. Before, the buttons
  at the bottom could be out of reach, also in the setup at the first start.
- The background programs need less memory on Windows.
- 28 more devices from ASUS, Corsair, Cooler Master, Cougar, AOC and Alienware. Their
  modules are downloaded in the app and were tested in simulation only.

## Known gaps

- An earlier test build of this version ran on one real Windows PC: installing, naming fans,
  "Spin faster" and the ready-made fan profiles worked there. Your own fan curves were not
  tested on real hardware. The fixes made after that test, for fan control after "Spin
  faster" among others, ran only on virtual machines and with simulated fans.
- On Linux, fan control was tested only with simulated fans.
- The automatic update inside the app has never run as a whole.
- The protection against freezes does not detect freezes later than a few minutes after
  the start.
- Most translations are machine-made.
- The Windows installer is not signed, so SmartScreen may warn.
