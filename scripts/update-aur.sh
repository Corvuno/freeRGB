#!/usr/bin/env bash
# Points the AUR package at a published release: scripts/update-aur.sh 0.1.0-beta.10
set -euo pipefail
version=${1:?Usage: update-aur.sh <version>}
cd "$(dirname "$0")/../packaging/aur/freergb-bin"
sum=$(curl -fsSL "https://github.com/leotrax3d/freeRGB/releases/download/v$version/freergb-$version-amd64.deb.sha256" | cut -d' ' -f1)
[[ "$sum" =~ ^[0-9a-f]{64}$ ]] || { echo 'No checksum for this release' >&2; exit 1; }
sed -i -e "s/^_upstream=.*/_upstream=$version/" -e 's/^pkgrel=.*/pkgrel=1/' -e "s/^sha256sums=.*/sha256sums=('$sum')/" PKGBUILD
if command -v makepkg >/dev/null; then
    makepkg --printsrcinfo > .SRCINFO
else
    echo 'makepkg not found: run "makepkg --printsrcinfo > .SRCINFO" on Arch' >&2
fi
