#!/usr/bin/env bash
# Starts the finished packages on a clean Ubuntu or Arch (run as root in a
# container without devices): the window opens, the background service answers
# and outlives the window. The installed package then goes through the first
# start by mouse, also with a virtual device and a simulated fan chip.
#   docker run --rm -v "$PWD:/src:ro" ubuntu:24.04 bash /src/scripts/test-linux-packages.sh /src/target/linux-dist
#   docker run --rm -v "$PWD:/src:ro" archlinux:base-devel bash /src/scripts/test-linux-packages.sh /src/target/linux-dist
# On Arch the package is built from the .deb with packaging/aur/freergb-bin.
set -euo pipefail
dir=$1
src=$(cd "$(dirname "$0")/.." && pwd)
export DEBIAN_FRONTEND=noninteractive APPIMAGE_EXTRACT_AND_RUN=1 FREERGB_SOFTWARE_RENDERER=1
deb=$(ls "$dir"/*.deb) image=$(ls "$dir"/*.AppImage)
version=$(basename "$image" | sed -n 's/^[Ff]ree[Rr][Gg][Bb][-_]\(.*\)[-_]\(x86_64\|amd64\).*/\1/p')
arch=; [ ! -e /etc/arch-release ] || arch=1
# A desktop always has these; what the packages need beyond that is theirs to
# bring. The last line is for the walk through the first start.
if [ "$arch" ]; then
  pacman -Syu --noconfirm --needed xorg-server-xvfb xorg-xauth xorg-xwininfo dbus libglvnd mesa fontconfig procps-ng file \
    at-spi2-core python-gobject xdotool >/tmp/pacman.log 2>&1 || { tail -30 /tmp/pacman.log; exit 1; }
else
  apt-get update -qq
  apt-get install -y -qq xvfb xauth x11-utils dbus libgl1 libegl1 libfontconfig1 procps file \
    at-spi2-core gir1.2-atspi-2.0 python3-gi libglib2.0-bin xdotool >/dev/null
fi
id tester >/dev/null 2>&1 || useradd -m tester

# Without -noreset the virtual screen restarts whenever its last program leaves,
# here xwininfo, and may refuse the app that connects at that moment.
try() { # name, version of the package, command
  local name=$1 version=$2 command=$3
  cat >/tmp/try.sh <<INNER
set -euo pipefail
export XDG_RUNTIME_DIR=\$(mktemp -d)
cd "\$XDG_RUNTIME_DIR"; sleep 2
$command >/tmp/$name.log 2>&1 &
fail() { echo "FAIL $name: \$1"; pgrep -af freergb || true; cat /tmp/$name.log; exit 1; }
for i in \$(seq 60); do xwininfo -root -tree | grep -i '"freergb' && break; sleep 1; done
xwininfo -root -tree | grep -qi '"freergb' || fail 'no window'
answers() { /tmp/freergb ctl daemon.version; }
for i in \$(seq 30); do answers && break; sleep 1; done
answers | grep -F '$version' || fail 'the service does not answer with $version'
pkill -x freergb-gui
sleep 3
answers >/dev/null || fail 'the service ended with the window'
/tmp/freergb ctl daemon.shutdown
echo "PASS $name $version"
INNER
  su tester -c "xvfb-run -a -s '-screen 0 1400x900x24 -noreset' dbus-run-session -- bash /tmp/try.sh"
}

walk() { # name, "" or "chip" or "updated"
  local name=$1 chip=$2
  cat >/tmp/walk.sh <<INNER
set -euo pipefail
export HOME=\$(mktemp -d) XDG_RUNTIME_DIR=\$(mktemp -d)
cd "\$HOME"
# The window describes itself only while a screen reader is announced. Newer
# versions of the accessibility service have only the first switch.
for key in IsEnabled ScreenReaderEnabled; do
  gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status \$key '<true>' >/dev/null || [ \$key != IsEnabled ]
done
if [ -n "$chip" ]; then
  export FREERGB_HWMON_ROOT=\$HOME/chip
  python3 "$src/scripts/simulate-fan-chip.py" "\$HOME/chip" & rig=\$!
  sleep 1
  freergbd --virtual-device >/tmp/$name.log 2>&1 &
  sleep 3
fi
[ "$chip" != updated ] || /tmp/freergb ctl onboarding.complete >/dev/null
freergb-gui >>/tmp/$name.log 2>&1 &
python3 "$src/scripts/walk-first-start.py" /tmp/freergb \${FREERGB_HWMON_ROOT:-} \$([ "$chip" != updated ] || echo --updated) || { echo "FAIL $name"; cat /tmp/$name.log; exit 1; }
pkill -x freergb-gui || true
/tmp/freergb ctl daemon.shutdown >/dev/null 2>&1 || true
[ -z "\${rig:-}" ] || kill "\$rig"
echo "PASS $name $version"
INNER
  su tester -c "xvfb-run -a -s '-screen 0 1400x900x24 -noreset' dbus-run-session -- bash /tmp/walk.sh"
}

package=$deb kind=deb
if [ "$arch" ]; then
  kind=arch
  su tester -c "cp -r '$src/packaging/aur/freergb-bin' ~/build && cp '$deb' ~/build/freergb-$version-amd64.deb"
  sum=$(sha256sum "$deb" | cut -d' ' -f1)
  sed -i "s/^_upstream=.*/_upstream=$version/; s/^sha256sums=.*/sha256sums=('$sum')/" /home/tester/build/PKGBUILD
  # Its dependencies are installed with the package, as for any user.
  su tester -c 'cd ~/build && makepkg --nodeps' >/tmp/makepkg.log 2>&1 || { cat /tmp/makepkg.log; exit 1; }
  package=$(ls /home/tester/build/*.pkg.tar.*)
fi
# The command line tool to ask the service with, before anything is installed.
mkdir /tmp/package
if [ "$arch" ]; then bsdtar -xf "$package" -C /tmp/package; else dpkg-deb -x "$package" /tmp/package; fi
install -m 755 /tmp/package/usr/bin/freergb /tmp/freergb
install -m 755 "$image" /tmp/freergb.AppImage
try appimage "$version" /tmp/freergb.AppImage
if [ "$arch" ]; then pacman -U --noconfirm "$package"; else apt-get install -y -qq "$package" >/dev/null; fi
try "$kind" "$version" freergb-gui
walk "$kind-first-start" ""
walk "$kind-first-start-fans" chip
walk "$kind-update-fans" updated
