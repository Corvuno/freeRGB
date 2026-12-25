#!/usr/bin/env bash
# pacman.sh <release .deb> <version> <out>: builds packaging/aur/freergb-bin from
# the given release and makes a signed pacman repository. Run on Arch, not as root.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/key.sh"
deb=$(realpath "$1")
mkdir -p "$3"
out=$(realpath "$3")
work=$(mktemp -d)
cp "$here"/../aur/freergb-bin/{PKGBUILD,freergb-bin.install} "$deb" "$work/"
cd "$work"
sum=$(sha256sum "$deb" | cut -d' ' -f1)
sed -i -e "s/^_upstream=.*/_upstream=$2/" -e "s/^sha256sums=.*/sha256sums=('$sum')/" PKGBUILD
# Repackaging only, so the runtime dependencies are not needed to build.
PKGDEST="$out" SRCDEST="$work" makepkg -d -f
cd "$out"
for package in *.pkg.tar.zst; do
    gpg --batch --yes -u "$KEYID" --detach-sign "$package"
done
repo-add --sign --key "$KEYID" freergb.db.tar.gz ./*.pkg.tar.zst
# Release assets cannot be symlinks.
for name in freergb.db freergb.files; do
    cp --remove-destination "$name.tar.gz" "$name"
    cp --remove-destination "$name.tar.gz.sig" "$name.sig"
done
rm -f ./*.old ./*.old.sig ./*.tar.gz ./*.tar.gz.sig
gpg --armor --export "$KEYID" > freergb.asc
