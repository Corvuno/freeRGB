#!/usr/bin/env python3
"""Goes through the first start of the running app by mouse, like a new user:
setup, tour, Cooling page. With --updated only the fan step, which a setup that
was finished before this step existed still gets once. Finds the buttons through
the accessibility tree, so it needs X11, xdotool, at-spi2-core and PyGObject.
Used by test-linux-packages.sh."""
import json
import re
import subprocess
import sys
import time
from pathlib import Path

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

TEXT = json.loads((Path(__file__).resolve().parent.parent / "crates/freergb-gui/locales/en.json").read_text())
# With a simulated fan chip: one name for each fan that turns, in its order.
CHIP = Path(sys.argv[2]) / "hwmon0" if len(sys.argv) > 2 else None
FANS = ["CPU", "Front", TEXT["cooling.role.pump"]] if CHIP else []


def nodes(node, depth=0):
    if node is None or depth > 40:
        return
    yield node
    for i in range(node.get_child_count()):
        yield from nodes(node.get_child_at_index(i), depth + 1)


def shown():
    """Everything the window tells a screen reader, as (name, node)."""
    found = []
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        try:
            if app and "freergb" in (app.get_name() or "").lower():
                found += [(n.get_name() or "", n) for n in nodes(app)]
        except gi.repository.GLib.Error:
            pass  # The page changed while it was read.
    return found


def names():
    return list(dict.fromkeys(name for name, _ in shown() if name))


def find(wanted):
    for name, node in shown():
        try:
            if name == wanted and node.get_state_set().contains(Atspi.StateType.ENABLED):
                box = node.get_extents(Atspi.CoordType.SCREEN)
                if box.width > 0 and box.height > 0:
                    return box.x + box.width // 2, box.y + box.height // 2
        except gi.repository.GLib.Error:
            pass
    return None


def wait(*wanted, seconds=20):
    """Name and place of the first of these that is there and rests."""
    end, last = time.time() + seconds, None
    while time.time() < end:
        now = next(((name, spot) for name in wanted if (spot := find(name))), None)
        if now and now == last:
            return now
        last = now
        time.sleep(0.4)
    sys.exit(f"FAIL: none of {wanted} appeared. The window shows: {names()}")


def click(name):
    _, (x, y) = wait(name)
    subprocess.run(["xdotool", "mousemove", str(x), str(y), "sleep", "0.2", "click", "1"], check=True)
    print(f"clicked {name!r}", flush=True)
    time.sleep(0.6)


def rpc(method, params=None):
    more = [json.dumps(params)] if params is not None else []
    out = subprocess.run([sys.argv[1], "ctl", method, *more], capture_output=True, text=True, check=True).stdout
    return json.loads(out)["result"]


def chip(fan):
    """Mode (1 is freeRGB, 5 the BIOS) and duty of a simulated header."""
    return tuple(int((CHIP / f"pwm{fan}{part}").read_text()) for part in ("_enable", ""))


def control_fans():
    """Chooses "Quiet" for all, reads the safety notice, and looks at the chip."""
    for name in FANS:
        wait(name)
    click(TEXT["cooling.simple.quiet"])
    for _ in range(30):
        name, _ = wait(TEXT["onboarding.continue"], TEXT["onboarding.safety.accept"])
        if name == TEXT["onboarding.safety.accept"]:
            break
        click(name)
    boxes = [name for name, node in shown() if node.get_role() == Atspi.Role.CHECK_BOX]
    if not boxes:
        sys.exit("FAIL: the safety notice asks for no confirmation")
    for name in boxes:
        click(name)
    click(TEXT["onboarding.safety.accept"])
    click(TEXT["onboarding.safety.yes"])
    end = time.time() + 20
    while time.time() < end and not (chip(1)[0] == chip(2)[0] == 1):
        time.sleep(0.5)
    time.sleep(5)
    now = [chip(fan) for fan in (1, 2, 3, 4)]
    print(f"chip under Quiet (mode, duty): {now}", flush=True)
    if not all(mode == 1 and duty >= 102 for mode, duty in now[:2]):
        sys.exit("FAIL: the named fans are not controlled, or below 40 %")
    if now[2] != (5, 120):
        sys.exit("FAIL: a header without a name was touched")
    if now[3][0] == 1 and now[3][1] != 255:
        sys.exit("FAIL: the pump was slowed down")
    rpc("daemon.shutdown")
    time.sleep(4)
    if any(chip(fan)[0] != 5 for fan in (1, 2, 3, 4)):
        sys.exit("FAIL: the fans did not return to the BIOS when the service ended")
    print("PASS fans: named, controlled, and back to the BIOS afterwards")


def choose_effect():
    """The light has to follow each choice, also of a device with its own effect."""
    device = rpc("devices.list")[0]["info"]["id"]
    rpc("device_effects.set", {"id": device, "effect": {"type": "rainbow_wave", "speed": 0.2, "scale": 2.0}})
    for name, kind in (("Breathing", "breathing"), ("Twinkle", "twinkle")):
        click(name)
        end = time.time() + 8
        while time.time() < end and rpc("effects.get")["type"] != kind:
            time.sleep(0.5)
        now = rpc("effects.get")["type"]
        print(f"effect after {name!r}: {now}", flush=True)
        if now != kind:
            sys.exit(f"FAIL: choosing {name!r} did not change the light")
        if device in json.dumps(rpc("device_effects.list")):
            sys.exit(f"FAIL: {device} keeps its own effect and does not show {name!r}")


def after_update():
    """The setup was finished before it asked for fans: only that step, once."""
    wait(TEXT["cooling.simple.title"], seconds=60)
    for name in FANS:
        click(name)
    click(TEXT["common.done"])
    wait(TEXT["nav.cooling"])
    time.sleep(2)
    if TEXT["common.next"] in names() or TEXT["onboarding.dialog"] in names():
        sys.exit(f"FAIL: the tour or the setup starts after the update: {names()}")
    click(TEXT["nav.cooling"])
    for name in FANS:
        wait(name)
    print("PASS after an update: the fans are asked for and then listed")


def main():
    if "--updated" in sys.argv:
        after_update()
        return
    wait(TEXT["onboarding.dialog"], seconds=60)
    seen = []
    steps = {
        TEXT["setup.wizard.title"]: TEXT["onboarding.continue"],
        TEXT["onboarding.test.title"]: TEXT["cooling.profileService.yes"],
        TEXT["tour.effects.title"]: TEXT["onboarding.continue"],
        TEXT["cooling.simple.title"]: TEXT["onboarding.summary.open"],
        TEXT["cooling.fanOverview.fans"]: TEXT["onboarding.summary.open"],
    }
    while len(seen) < 12:
        title, _ = wait(*steps, seconds=30)
        seen.append(title)
        print(f"step {title!r}: {names()}", flush=True)
        if title == TEXT["tour.effects.title"]:
            choose_effect()
        if title == TEXT["cooling.simple.title"]:
            for name in FANS:
                click(name)
        click(steps[title])
        if steps[title] == TEXT["onboarding.summary.open"]:
            break
    if seen[-1] not in (TEXT["cooling.simple.title"], TEXT["cooling.fanOverview.fans"]):
        sys.exit(f"FAIL: the setup has no fan step: {seen}")
    for _ in range(8):
        name, _ = wait(TEXT["common.next"], TEXT["common.done"])
        click(name)
        if name == TEXT["common.done"]:
            break
    click(TEXT["nav.cooling"])
    time.sleep(2)
    page = names()
    print(f"Cooling page: {page}", flush=True)
    reasons = [text for key, text in TEXT.items() if re.match(r"cooling\.(board|simple\.none|simple\.all|fanOverview\.noControllable|hwmonSection)", key)]
    if not any(text.split("{")[0] in name for text in reasons for name in page):
        sys.exit("FAIL: the Cooling page shows neither fans nor why there are none")
    for item in ("nav.lighting", "nav.devices", "nav.monitoring", "nav.settings"):
        click(TEXT[item])
    if rpc("daemon.version")["daemon_version"] == "":
        sys.exit("FAIL: the service stopped answering")
    print(f"PASS first start: {len(seen)} steps, tour and Cooling page")
    if CHIP:
        click(TEXT["nav.cooling"])
        control_fans()


main()
