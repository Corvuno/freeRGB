#!/usr/bin/env bash
# Starts the finished AppImage and .deb on a clean Ubuntu (run as root in a
# container without devices): the window opens, the background service answers
# and outlives the window.
#   docker run --rm -v "$PWD:/src:ro" ubuntu:24.04 bash /src/scripts/test-linux-packages.sh /src/target/linux-dist
set -euo pipefail
dir=$1
export DEBIAN_FRONTEND=noninteractive APPIMAGE_EXTRACT_AND_RUN=1 FREERGB_SOFTWARE_RENDERER=1
apt-get update -qq
# A desktop always has these; what the packages need beyond that is theirs to bring.
apt-get install -y -qq xvfb xauth x11-utils dbus libgl1 libegl1 libfontconfig1 procps file >/dev/null
id tester >/dev/null 2>&1 || useradd -m tester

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
  su tester -c "xvfb-run -a dbus-run-session -- bash /tmp/try.sh"
}

deb=$(ls "$dir"/*.deb) image=$(ls "$dir"/*.AppImage)
version=$(basename "$image" | sed -n 's/^[Ff]ree[Rr][Gg][Bb][-_]\(.*\)[-_]\(x86_64\|amd64\).*/\1/p')
# The command line tool to ask the service with, before anything is installed.
dpkg-deb -x "$deb" /tmp/deb && install -m 755 /tmp/deb/usr/bin/freergb /tmp/freergb
install -m 755 "$image" /tmp/freergb.AppImage
try appimage "$version" /tmp/freergb.AppImage
apt-get install -y -qq "$deb" >/dev/null
try deb "$version" freergb-gui
