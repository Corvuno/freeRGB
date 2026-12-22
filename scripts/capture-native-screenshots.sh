#!/usr/bin/env bash
# Captures the README/website gallery from the native GUI against a real
# freergbd with only a virtual device (no hardware). Needs Xvfb, xdotool and
# ImageMagick; build first: cargo build -p freergb-daemon -p freergb-gui
# Usage: LANGX=en xvfb-run -s "-screen 0 1600x1000x24 +extension GLX" bash scripts/capture-native-screenshots.sh
set -u
mkdir -p /tmp/caps
export XDG_RUNTIME_DIR=/tmp/frt XDG_CONFIG_HOME=/tmp/frc XDG_DATA_HOME=/tmp/frd LIBGL_ALWAYS_SOFTWARE=1 FREERGB_LANG=$LANGX
rm -rf /tmp/frt /tmp/frc /tmp/frd; mkdir -p /tmp/frt /tmp/frc /tmp/frd; chmod 700 /tmp/frt
target/debug/freergbd --no-hardware --virtual-device --no-modules >/tmp/d.log 2>&1 &
sleep 2
python3 -c "
import socket,json;s=socket.socket(socket.AF_UNIX);s.connect('/tmp/frt/freergb.sock');s.sendall(json.dumps({'jsonrpc':'2.0','id':1,'method':'onboarding.complete'}).encode()+b'\n');s.recv(999)"
target/debug/freergb-gui-legacy 2>/tmp/err &
sleep 6
W=$(xdotool search --name freeRGB | head -1); xdotool windowmove $W 0 0 windowsize $W 1600 1000; sleep 2
shot(){ xdotool mousemove 100 $2 click 1; sleep 2; import -window root -crop 1600x1000+0+0 /tmp/caps/$1.png; }
shot marketplace 134; shot lighting 178; shot layout 222; shot profiles 266; shot devices 350; shot headers 394; shot cooling 438; shot monitoring 482; shot macros 590; shot settings 938
kill %1 %2
