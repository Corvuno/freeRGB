# Installation

The Windows installer can be built locally or through the GitHub Package workflow.
See the README for current prereleases and known issues. For actual hardware use, close SignalRGB/iCUE
first; the daemon also detects common conflicts. Virtual demo mode can run alongside them.

## Windows 10 / 11

Installer artifact: `target/dist/freeRGB-<version>-windows-x86_64-setup.exe` after packaging.
It installs machine-wide under Program Files with an uninstaller and an initial
UAC prompt. Start Menu entries (including Demo) default on; the desktop shortcut
defaults off. Machine-wide login startup always starts the daemon/tray.
Windows login starts only the background daemon, without opening a GUI. The main
shortcut opens the native GUI. It needs no WebView2 or other browser runtime.
Upgrades remove the former **freeRGB Classic** shortcut and `freergb-desktop.exe`.
Shortcut choices are retained on upgrades; deselection removes those shortcuts.
Motherboard support (driver and protected service) is off by default and must be
selected in setup or with the exact `/WITHMAINBOARD` argument. An existing
service is updated in either case. Setup never installs it on laptops, and removes
it there if an earlier version did (see `COOLING_SAFETY.md`). Fan control still requires separate safety acknowledgement
and channel identification. See
`MAINBOARD_INSTALLATION.md`. The README logo is
used for Setup, installed executables, shortcuts and the GUI window.
See `UPDATES.md`. Running the installer is a separate user action.

An optional **Andere RGB-Programme** page lists recognized installed SignalRGB,
Razer Synapse/Chroma/Central, Corsair iCUE, OpenRGB and Logitech G HUB entries.
Everything is unchecked. Select products and click the explicit uninstaller button,
then confirm the list to start their registered manufacturer uninstallers. **Next**
alone never uninstalls anything, and silent setup never runs these uninstallers.
Manufacturer dialogs may require administrator approval or a restart. Unsupported
or ambiguous entries can be removed through Windows Settings → Apps. Setup does
not execute per-user HKCU uninstaller commands with its elevated privileges;
those programs and legacy per-user freeRGB installs must be removed through Apps.
Setup does not delete third-party files, drivers or registry leftovers itself. Actual vendor
uninstall acceptance has not been performed.

Upgrade/uninstall requests graceful shutdown only if the daemon's canonical
executable path matches the installed copy. Other checkouts are left running.
Older daemons without this guarded API must be stopped manually before upgrading.
Close the GUI when prompted by Windows/Setup; the tray helper only terminates
the installed executable after checking its process handle and full path. Uninstall preserves `%APPDATA%\freeRGB` (profiles, curves, macros and settings).

`scripts/test-installer.ps1 -ModelOnly -Compiler PATH` checks product recognition
and uninstall command parsing without installing anything. The Package workflow
also runs an install/reinstall/uninstall lifecycle on an ephemeral Windows runner,
including task defaults/removal, graceful scoped shutdown and preserved profile
data. Personal machines are explicitly refused for that lifecycle test. Logs are
uploaded as a separate artifact. A passing runner result is required before claiming
full installer lifecycle acceptance. This is same-version upgrade-path testing;
cross-version update, signing and vendor-uninstaller interaction remain separate.

Source build:

Requirements: [Rust](https://rustup.rs/) (stable, MSVC toolchain) and the Visual Studio
Build Tools with the "Desktop development with C++" workload.

```powershell
git clone https://github.com/leotrax3d/freeRGB.git
cd FreeRGB
cargo install --path crates/freergb-daemon   # freergbd
cargo install --path crates/freergb-cli      # freergb
cargo install --path crates/freergb-gui-slint # freergb-gui
cargo install --path crates/freergb-gui      # freergb-launcher, freergb-gui-legacy
```

Run `freergb-launcher` (or `freergb-launcher --demo` for the virtual demo).
The launcher starts the daemon when needed and opens the GUI. Use `--daemon-only`
to start without any window. No administrator
rights are needed for supported USB HID devices. For backend development the daemon
also accepts `--enable-link-hub` for experimental LINK RGB.

For source installations, autostart is not set up automatically. To start the service at logon, create a shortcut to
`%USERPROFILE%\.cargo\bin\freergb-launcher.exe --daemon-only` in `shell:startup`.

State and profiles: `%APPDATA%\freeRGB\` (`state.json`, `profiles\`).

## Linux

One command, also in fish. It installs the Arch package, the .deb or the AppImage,
whichever fits, checks the download against the release checksum, and updates
when run again:

```sh
curl -fsSL https://raw.githubusercontent.com/leotrax3d/freeRGB/main/scripts/install-linux.sh | sh
```

Add `-s -- uninstall` after `sh` to remove it.

### Package sources (apt, pacman, dnf)

The script adds a signed source once; after that freeRGB updates with the system
(`apt upgrade`, `pacman -Syu`, `dnf upgrade`). The sources live in the release
`linux-repo`, the dnf index on the website. They are filled after each release by
the workflow "Linux package sources".

The owner creates the signing key once. It stays in a GitHub secret:

```sh
gpg --batch --passphrase '' --quick-generate-key 'freeRGB packages' rsa4096 sign never
gpg --armor --export-secret-keys 'freeRGB packages' | gh secret set FREERGB_REPO_GPG_KEY -R leotrax3d/freeRGB
gh workflow run linux-repo.yml -R leotrax3d/freeRGB
```

Keep a backup of the key: with a new one, every user has to run the script again.

Status: Linux hardware is untested. CI builds and tests the workspace on Ubuntu.

### AppImage and packages

1. Get the AppImage or the `.deb` from the [releases](https://github.com/leotrax3d/freeRGB/releases).
2. AppImage: allow the file to be executed (file manager → Properties, or
   `chmod +x freeRGB-*.AppImage`) and open it. `.deb`: install it and open
   freeRGB from the application menu.

Nothing else is needed. The packages need glibc 2.39 or newer (Ubuntu 24.04,
Debian 13, current Arch, CachyOS or Fedora).

- **Service.** The app starts the background service if none runs. It is a
  separate process: it stays when you close the window, and a second start only
  opens another window. If an older version of the service is still running, the
  app replaces it. If it cannot start, the window shows why and offers another
  try. The output of the last start is in `~/.cache/freergb/service.log`.
- **Stop.** Settings → Service → Stop service. Devices return to their own
  lighting and fans to the firmware. Signing out does the same.
- **Start at login** is off. The switch in the settings writes
  `~/.config/autostart/freergb.desktop`, which starts only the service, 45 seconds
  after you sign in (see "Never freeze the computer on every start" in
  `COOLING_SAFETY.md`). If you move the AppImage, open it once to update the entry.
- **Device access.** Linux keeps USB HID devices closed to normal programs. The
  packages install a udev rule for that. From an AppImage, the app names the
  supported devices it cannot open and offers to install the same rule as
  `/etc/udev/rules.d/60-freergb.rules`, after the password prompt of your desktop
  (`pkexec`). Without it the app works, but these devices stay dark. To undo it:
  `sudo rm /etc/udev/rules.d/60-freergb.rules`.

### Build from source

Use stable Rust (the locked dependency graph requires Rust 1.90 or newer;
CI uses Rust 1.99.1).

Build dependencies (Debian/Ubuntu names):

```bash
sudo apt install build-essential pkg-config libudev-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libgl1-mesa-dev \
  libpipewire-0.3-dev libspa-0.2-dev libclang-dev libasound2-dev libgbm-dev libfontconfig-dev \
  libglib2.0-dev
```

Build and install:

```bash
git clone https://github.com/leotrax3d/freeRGB.git
cd FreeRGB
cargo install --path crates/freergb-daemon
cargo install --path crates/freergb-cli
cargo install --path crates/freergb-gui-slint
cargo install --path crates/freergb-gui
```

Run `freergb-gui`. The rest is as above; the app starts the `freergbd` next to it.
A debug build (`cargo run`) never starts the service by itself, so that it cannot
open real devices by accident.

### AUR (Arch Linux)

`packaging/aur/freergb-bin` installs the binaries of the published release,
including the udev rules and the user unit. It is not on the AUR yet. Build it
yourself:

```bash
git clone https://github.com/leotrax3d/freeRGB.git
cd freeRGB/packaging/aur/freergb-bin
makepkg -si
freergb-gui
```

To publish it (needs an AUR account with your SSH key; registration was closed
on 2026-12-22): `git clone ssh://aur@aur.archlinux.org/freergb-bin.git`, copy
`PKGBUILD`, `.SRCINFO` and `freergb-bin.install` into it, commit and push. After
each release run `scripts/update-aur.sh <version>`.

### Flatpak

Releases made after this file was added carry `freeRGB-<version>-x86_64.flatpak`:

```bash
flatpak install --user ./freeRGB-*-x86_64.flatpak
flatpak run io.github.leotrax3d.freeRGB
```

The sandbox cannot install udev rules. Do it once on the host (the Devices page
copies this command):

```bash
flatpak run --command=cat io.github.leotrax3d.freeRGB /app/share/freergb/60-freergb.rules | sudo tee /etc/udev/rules.d/60-freergb.rules >/dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger
```

What the Flatpak cannot do, unlike the .deb and AUR packages:

- Control fans. `/sys` is read-only in the sandbox.
- Detect other RGB programs, or switch profiles by the program in the foreground.
  Close OpenRGB and similar yourself.
- Start by itself at login.

Do not run the Flatpak and a natively installed freeRGB at the same time: both
services would write to the same devices. The service keeps running after the
window closes; stop it with `flatpak kill io.github.leotrax3d.freeRGB`.

The Flatpak is not on Flathub. Flathub does not accept manifests written with AI
help, and this one was.

### Device permissions (udev) by hand

The daemon runs as your user and needs read/write access to the devices' `hidraw` nodes.
[`packaging/linux/60-freergb.rules`](../packaging/linux/60-freergb.rules) grants that to the
logged-in user for supported devices only: those with a built-in driver and those of
the released hardware modules (list generated by `scripts/udev-rules.py`):

```bash
sudo install -m 0644 packaging/linux/60-freergb.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Check it worked (re-plug the device if needed):

```bash
freergb discover        # supported devices listed with their adapter
freergb bragi probe     # read-only; prints firmware and mode of a K70 CORE
```

### Run as a user service (systemd), optional

Use this instead of "Start at login" if you want systemd to supervise the service. The
`.deb` contains the unit already: `systemctl --user enable --now freergbd`. From source:

```bash
install -Dm0644 packaging/linux/freergbd.service ~/.config/systemd/user/freergbd.service
systemctl --user daemon-reload
systemctl --user enable --now freergbd
journalctl --user -u freergbd -f      # logs
```

The unit stops the service with SIGINT, which hands every device back to its hardware
lighting before exit.

State and profiles: `$XDG_CONFIG_HOME/freergb/` (usually `~/.config/freergb/`).
API socket: `$XDG_RUNTIME_DIR/freergb.sock`.

## Uninstall

```bash
cargo uninstall freergb-daemon freergb-cli freergb-gui-slint freergb-gui
```

Linux: switch off "Start at login" and stop the service in the settings first, then
remove the package or the AppImage, `/etc/udev/rules.d/60-freergb.rules` and the user unit. Windows source
installations: remove your startup shortcut. Installer installations: use Windows
Settings → Apps → freeRGB → Uninstall. Delete the state directory separately only
if you want to drop profiles and settings.


## Optional sensor and GPU components

Nothing here is mandatory. CPU/GPU temperatures on Windows come from the
optional LHM provider below and drive temperatures from a built-in unprivileged
reader; on Linux from the kernel hwmon drivers (`k10temp`,
`coretemp`, `amdgpu`, `nvme`, `drivetemp`). NVIDIA GPU fan control uses the NVML
library that ships with the NVIDIA driver (no extra install) and needs
administrator/root rights to set speeds. AMD GPU fan control on Windows uses
ADLX (`amdadlx64.dll`, installed with AMD Software; no extra install). See `COOLING_SOURCES_GPU.md`.

## Optional motherboard backend

Normal installation/startup requires no PawnIO, LHM or additional .NET runtime.
The experimental Windows motherboard reader is opt-in and currently read-only.
Setup includes our helper and an unchecked optional page for verified LHM/PawnIO
and missing .NET 4.8 downloads/installation. It does not bundle upstream installers.
See `MAINBOARD_INSTALLATION.md`; preparing dependencies does not yet solve the
normal-user privilege broker or enable real fan control. Advanced users with a trusted
LHM 0.9.6 runtime, an already-running PawnIO driver and the required rights can use
`freergb-launcher --mainboard-library "C:\path to\LHM"`. The option is forwarded
only when starting a new daemon; it does not reconfigure an already-running daemon.
It is incompatible with `--demo`. The launcher itself never requests automatic elevation; an existing successful
installer opt-in also selects the prepared runtime without editing shortcut targets. See `MAINBOARD_SUPPORT.md` for limitations and outstanding validation.

Experimental driver-free motherboard RGB/ARGB via known ASUS USB interfaces is
documented in `MAINBOARD_RGB.md`; it requires separate explicit activation.
