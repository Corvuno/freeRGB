#!/usr/bin/env python3
"""Plays a Linux fan chip in a directory, for freergbd with FREERGB_HWMON_ROOT
set to it. Fans follow the written duty. Test data only, no hardware."""
import sys
import time
from pathlib import Path

root = Path(sys.argv[1])
# name, firmware speed, firmware duty (0-255), speed at full duty
FANS = [("CPU Fan", 1120, 140, 2000), ("System Fan 1", 860, 110, 1800), ("System Fan 2", 0, 120, 0), ("AIO Pump", 2450, 255, 2450)]


def write(path, value):
    (root / path).parent.mkdir(parents=True, exist_ok=True)
    (root / path).write_text(f"{value}\n")


write("hwmon0/name", "nct6798")
for i, (label, rpm, duty, _) in enumerate(FANS, 1):
    for name, value in (("fan{}_label", label), ("pwm{}_label", label), ("fan{}_input", rpm), ("pwm{}", duty), ("pwm{}_enable", 5), ("pwm{}_mode", 1)):
        write("hwmon0/" + name.format(i), value)
write("hwmon0/temp1_label", "Mainboard")
write("hwmon0/temp1_input", 38000)
write("hwmon1/name", "k10temp")
write("hwmon1/temp1_label", "Tctl")
write("hwmon1/temp1_input", 52000)
speed = [fan[1] for fan in FANS]
while True:
    for i, (_, rpm, _, full) in enumerate(FANS, 1):
        try:
            manual = (root / f"hwmon0/pwm{i}_enable").read_text().strip() == "1"
            duty = int((root / f"hwmon0/pwm{i}").read_text())
        except ValueError:
            continue  # Just being written.
        speed[i - 1] += ((full * duty / 255 if manual else rpm) - speed[i - 1]) * 0.5
        write(f"hwmon0/fan{i}_input", round(speed[i - 1]))
    time.sleep(0.4)
