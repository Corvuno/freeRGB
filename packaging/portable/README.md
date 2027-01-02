# Portable folder

freeRGB can run from a folder of its own, without being installed. This directory holds
what that folder has besides the programs in `app`:

* `freeRGB.exe` (`src/bin/start.rs`) installs an update package that lies there and runs
  `start.ps1`. A copy of it is `app\freergb-launcher.exe`.
* `start.ps1` starts the service and the window. `Start.cmd` and `Stop.cmd` call it with a
  console.

Closing the window leaves the lights on. `app\freergb-tray.exe` is the icon beside the
clock that opens the window again; its "Quit freeRGB" runs `start.ps1 -Close`, which closes
the window, the icon and the service.

It is a workspace of its own and uses nothing of the other crates.

## Updating

Put the zip of a newer version into the folder or next to the folder and start freeRGB. At
sign-in it works too. The zip can stay there or be deleted.

1. The zip has to be complete and signed with the key of `package-key.txt`. `package.json`
   in it lists every file with its size and SHA-256 and carries the build number; only a
   higher one is an update. Files that are not listed are ignored.
2. It is unpacked to `update\new`, and its programs have to run. Only then is freeRGB closed.
3. The settings are copied to `update\settings`, and the version is exchanged by renaming.
   Only the parts named in `src/package.rs` are touched. A cut-off exchange is undone at the
   next start.
4. The new version has to answer and keep its window open. Otherwise the version before
   comes back with the settings from before, and that package is not tried again.

`update\log.txt` tells what happened. Someone who can write to the folder can replace
`freeRGB.exe` as well; the signature protects against a wrong or damaged download, not
against that.

## Making a package

Fill a folder with the parts, sign it, zip it:

    cargo build --release --target x86_64-pc-windows-gnu --bin freeRGB
    cargo run --bin pack -- <folder> <build> <name> <key file>

The zip has to start with `freeRGB` in its name. The key file holds 64 hexadecimal
characters and never belongs in the repository.
