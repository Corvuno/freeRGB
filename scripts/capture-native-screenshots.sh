#!/usr/bin/env bash
# Captures the README/website gallery from the Slint GUI. The devices, fans and
# sensor readings are simulated by scripts/demo-daemon.py in front of a
# `freergbd --no-hardware`; nothing touches hardware. Needs Xvfb, xdotool,
# ImageMagick and python3. See docs/screenshots/README.md.
set -eu
cd "$(dirname "$0")/.."
out=docs/screenshots
tmp=$(mktemp -d)
mkdir -m 700 "$tmp/real" "$tmp/demo"
mkdir -p "$tmp/config/freergb"
export XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export FREERGB_LANG=en FREERGB_SOFTWARE_RENDERER=1 SLINT_SCALE_FACTOR=1.25
echo '{"theme":2}' >"$XDG_CONFIG_HOME/freergb/window.json" # dark

XDG_RUNTIME_DIR="$tmp/real" target/release/freergbd --no-hardware --virtual-device --no-modules >"$tmp/daemon.log" 2>&1 &
daemon=$!
sleep 2
DEMO_HEADERS=1 DEMO_FANS=1 python3 scripts/demo-daemon.py "$tmp/real/freergb.sock" "$tmp/demo/freergb.sock" >"$tmp/demo.log" 2>&1 &
proxy=$!
trap 'kill $proxy $daemon 2>/dev/null || true; rm -rf "$tmp"' EXIT
sleep 2
python3 - "$tmp/real/freergb.sock" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
calls = [("onboarding.complete", None)] + [("profiles.save", {"name": n}) for n in ("Evening", "Focus", "Work")]
for number, (method, params) in enumerate(calls):
    s.sendall(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params}).encode() + b"\n")
    s.recv(999)
PY

# shot NAME PAGE [X Y]: open a page, optionally click once, save the window.
shot() {
    XDG_RUNTIME_DIR="$tmp/demo" target/release/freergb-gui --page "$2" >"$tmp/$1.log" 2>&1 &
    gui=$!
    sleep 6
    window=$(xdotool search --name freeRGB | head -1)
    xdotool windowmove "$window" 0 0 windowsize "$window" 1600 1000
    sleep 3
    if [ $# -gt 2 ]; then
        xdotool mousemove "$3" "$4" click 1
        sleep 3
    fi
    import -window root -crop 1600x1000+0+0 "$out/$1.png"
    kill "$gui"
    wait "$gui" 2>/dev/null || true
}
shot lighting 0
shot devices 1
shot layout 1 1416 59
shot profiles 2
shot cooling 3
shot monitoring 4
shot macros 5
shot marketplace 6
shot settings 7
