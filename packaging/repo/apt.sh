#!/usr/bin/env bash
# apt.sh <release .deb> <out>: a signed flat apt repository.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/key.sh"
mkdir -p "$2"
cp "$1" "$2/"
cd "$2"
apt-ftparchive packages . > Packages
gzip -9nkf Packages
apt-ftparchive -o APT::FTPArchive::Release::Origin=freeRGB -o APT::FTPArchive::Release::Label=freeRGB release . > ../Release
mv ../Release Release
gpg --batch --yes -u "$KEYID" --clearsign -o InRelease Release
gpg --batch --yes -u "$KEYID" -abs -o Release.gpg Release
gpg --armor --export "$KEYID" > freergb.asc
