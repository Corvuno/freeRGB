#!/usr/bin/env bash
# Builds the self-written freeRGB setup (crates/freergb-installer).
# Usage: packaging/build-setup.sh <release-bin-dir> <output>
# Windows (Git Bash): files are laid out flat like the old Inno Setup.
# Linux: bin/ + share/ (desktop file, icon, user unit, udev rules).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
bin=${1:?release bin dir}; out=${2:?output}
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    for f in freergb-launcher freergb-gui freergb-gui-legacy freergb-tray freergbd freergb-mainboard \
             freergb-keyboard-input freergb-mainboard-service freergb; do
      [ -f "$bin/$f.exe" ] && cp "$bin/$f.exe" "$stage/"
    done
    cp "$root"/packaging/windows/{install-mainboard.ps1,remove-mainboard.ps1,mainboard-prerequisites.psm1,mainboard-packages.json,stop-installed-tray.ps1} "$stage/"
    setup="$bin/freergb-setup.exe" ;;
  *)
    mkdir -p "$stage/bin" "$stage/share"
    for f in freergb freergbd freergb-gui freergb-gui-legacy freergb-tray freergb-screen-capture; do
      [ -f "$bin/$f" ] && cp "$bin/$f" "$stage/bin/"
    done
    cp "$root/packaging/linux/freergb.desktop" "$root/packaging/linux/freergbd.service" \
       "$root/packaging/linux/60-freergb.rules" "$stage/share/"
    cp "$root/assets/icons/freergb-256.png" "$stage/share/freergb.png"
    setup="$bin/freergb-setup" ;;
esac
mkdir -p "$stage/licenses"
cp "$root"/{LICENSE-MIT,LICENSE-APACHE,NOTICE,THIRD_PARTY_NOTICES.md,SOURCE_OFFER.md} "$stage/licenses/"
"$setup" --pack "$stage" "$out"
