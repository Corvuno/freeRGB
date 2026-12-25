#!/usr/bin/env bash
# rpm.sh <release .deb> <version> <out> <package base URL>: repackages the
# release as a signed rpm with dnf metadata. Run on Fedora.
# The metadata is served by the website, the package itself by the release.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/key.sh"
deb=$(realpath "$1")
version=${2/-/\~}
mkdir -p "$3"
out=$(realpath "$3")
work=$(mktemp -d)
cd "$work"
ar x "$deb"
mkdir payload
tar -C payload -xf data.tar.*
cat > freergb.spec <<SPEC
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
Name: freergb
Version: $version
Release: 1
Summary: RGB lighting, monitoring and fan control (beta)
License: MIT OR Apache-2.0
URL: https://github.com/leotrax3d/freeRGB
# Linked libraries are found by rpmbuild; these are loaded at run time.
Requires: pulseaudio-utils, fontconfig, libX11, libXcursor, libXi, libxkbcommon, libxkbcommon-x11
Requires: libwayland-client, libwayland-egl, libglvnd-egl, libglvnd-glx, mesa-libgbm
Recommends: xdg-desktop-portal

%description
Beta software, for testing only and at your own risk.

%install
cp -a $work/payload/. %{buildroot}/

%post
udevadm control --reload-rules && udevadm trigger --subsystem-match=hidraw || :

%files
/usr/bin/*
/usr/lib/udev/rules.d/*
/usr/lib/systemd/user/*
/usr/share/applications/*
/usr/share/icons/hicolor/256x256/apps/*
/usr/share/doc/freergb
/usr/share/licenses/freergb
SPEC
rpmbuild --define "_topdir $work/rpm" -bb freergb.spec
# Asset names cannot contain a tilde.
cp rpm/RPMS/x86_64/*.rpm "$out/freergb-$2.x86_64.rpm"
rpmsign --define "_gpg_name $KEYID" --addsign "$out"/*.rpm
createrepo_c --simple-md-filenames --general-compress-type=gz --baseurl "$4" "$out"
gpg --batch --yes -u "$KEYID" --armor --detach-sign "$out/repodata/repomd.xml"
gpg --armor --export "$KEYID" > "$out/freergb.asc"
