#!/usr/bin/env python3
"""Development proxy: shows a full desk of simulated devices to a freeRGB GUI.

Forwards every call to a real freergbd (started with --no-hardware) and
replaces only device and sensor lists, so nothing here can touch hardware.

  XDG_RUNTIME_DIR=/tmp/real  freergbd --no-hardware --virtual-device --no-modules
  scripts/demo-daemon.py /tmp/real/freergb.sock /tmp/demo/freergb.sock
  XDG_RUNTIME_DIR=/tmp/demo  freergb-gui

DEMO_HEADERS=1 also simulates a motherboard RGB controller and a keyboard with
reaction support, DEMO_FANS=1 motherboard fan headers,
DEMO_NETWORK=1 the entered network strips as connected devices,
DEMO_BOARD=1 the protected Windows cooling service. For the setup wizard, start freergbd with --no-state.
"""
import json, math, os, socket, sys, threading, time

REAL, DEMO = sys.argv[1:3]
START = time.time()


def device(id, name, vendor, kind, leds, x, y, w, h):
    return {"info": {"id": id, "name": name, "vendor": vendor, "kind": kind, "usb_vid": None, "usb_pid": None,
                     "serial": None, "firmware": None},
            "status": "Connected", "brightness": 1.0, "region": {"x": x, "y": y, "w": w, "h": h},
            "leds": leds, "frames": 0, "dropped": 0, "last_error": None, "sensors": []}


DEVICES = [
    device("demo:keyboard", "K70 CORE", "Corsair", "Keyboard", 104, 0.02, 0.45, 0.42, 0.5),
    device("demo:mouse", "Viper Mini", "Razer", "Mouse", 3, 0.48, 0.5, 0.08, 0.35),
    device("demo:fans", "iCUE LINK Hub", "Corsair", "FanHub", 60, 0.6, 0.05, 0.38, 0.35),
    device("demo:strip", "ARGB header", "ASUS", "LightingController", 42, 0.02, 0.05, 0.54, 0.2),
]
BY_ID = {d["info"]["id"]: d for d in DEVICES}
for d in DEVICES:
    d["hardware_verified"] = d["info"]["name"] in ("K70 CORE", "iCUE LINK Hub")
FAN_ZONES = [{"name": f"Fan {i + 1}", "leds": list(range(i * 20, i * 20 + 20))} for i in range(3)]
HEADERS = os.environ.get("DEMO_HEADERS") == "1"
FANS = os.environ.get("DEMO_FANS") == "1"
if HEADERS:
    BY_ID["demo:strip"]["info"].update(usb_vid=0x0B05, usb_pid=0x19AF)
MAINBOARD = {"settings": {"enabled": True, "controllers": {"0b05:19af": [{"leds": 42, "name": "Case strip"}]}},
             "max_headers": 4, "max_leds": 512, "fan_presets": [8, 12, 16, 24], "vendor_software": [], "error": None,
             "detected": {"0b05:19af": {"fixed_leds": 0, "headers": [{"present": True}, {"present": False}]}},
             "fixed_headers": {}}


def wave(base, swing, period):
    return round(base + swing * math.sin((time.time() - START) / period), 1)


def sensors():
    rows = [("cpu", "CPU", "°C", wave(52, 9, 11)), ("gpu", "GPU", "°C", wave(47, 6, 17)),
            ("liquid", "Liquid", "°C", wave(31, 1.5, 40)), ("fan1", "Fan 1", "RPM", round(wave(920, 90, 11))),
            ("fan2", "Fan 2", "RPM", round(wave(940, 80, 11))), ("pump", "Pump", "RPM", round(wave(2310, 25, 7)))]
    return [{"id": i, "name": n, "unit": u, "value": v, "age_ms": 200} for i, n, u, v in rows]


def hwmon():
    """Motherboard fan headers; changes are refused because nothing is there."""
    pwms = [(1, "CPU fan", 46, 920), (2, "Case front", 38, 710), (3, "Case rear", 41, 760), (4, "Pump", 100, 2310)]
    curve = forward_call("cooling.curves.list").get("Quiet")
    assignments = [{"channel_id": "nct6799/pwm4", "mode": "manual", "percent": 100.0, "pump": True}]
    if curve:
        assignments += [{"channel_id": f"nct6799/pwm{i}", "mode": "curve", "curve": curve, "sensor_id": "nct6799/temp1",
                         "pump": False} for i in (1, 2)]
    return {"started": True, "paused": False, "floor_percent": 25.0, "board": None, "assignments": assignments,
            "status": [{"channel_id": a["channel_id"], "state": "running", "message": ""} for a in assignments],
            "chips": [{"id": "nct6799", "name": "nct6799",
                       "temps": [{"index": 1, "label": "CPU", "celsius": wave(52, 9, 11)}],
                       "fans": [{"index": i, "rpm": round(wave(rpm, rpm / 15, 11))} for i, _, _, rpm in pwms],
                       "pwms": [{"channel_id": f"nct6799/pwm{i}", "label": n, "percent": p, "writable": True,
                                 "paired_fan": i} for i, n, p, _ in pwms]}]}


def fan_channels():
    """The same headers as fan channels, and the names the user gave them."""
    device_id = "mainboard.hwmon:nct6799"
    rows, bindings = [], []
    for header in hwmon()["chips"][0]["pwms"]:
        number = header["paired_fan"]
        pwm, fan = f"nct6799/pwm{number}", f"nct6799/fan{number}"
        speed = hwmon()["chips"][0]["fans"][number - 1]["rpm"]
        for kind, id, value in (("control", pwm, header["percent"]), ("fan", fan, speed)):
            rows.append({"provider": "mainboard.hwmon", "device_id": device_id, "id": id, "kind": kind,
                         "name": header["label"], "control_available": kind == "control", "writable": True,
                         "reading": {"id": id, "value": value, "age_ms": 100}})
        bindings.append({"provider": "mainboard.hwmon", "device_id": device_id, "control_id": pwm,
                         "tachometer_id": fan, "header": header["label"],
                         "role": "pump" if header["label"] == "Pump" else "fan", "electrical_mode": "pwm"})
    return rows, {"config": {"version": 1, "bindings": bindings}, "assignments": []}


def forward_call(method):
    reply = forward(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method}).encode() + b"\n")
    return json.loads(reply).get("result") or {}


def forward(line):
    with socket.socket(socket.AF_UNIX) as s:
        s.connect(REAL)
        s.sendall(line)
        return s.makefile("rb").readline()


def network_strips():
    """The network strips on the service's list, shown as if they were driven."""
    strips = []
    for t in forward_call("network.get").get("devices", []) if os.environ.get("DEMO_NETWORK") == "1" else []:
        id = f"net:{t['protocol']}:{t['address']}" + (f":{t.get('universe', 1)}" if t["protocol"] == "e131" else "")
        strips.append(device(id, t["name"], t["protocol"].upper(), "LightingController", t.get("leds", 60), 0, 0, 1, 1)
                      | {"hardware_verified": False})
    return strips


BOARD_BASE = "/lpc/nct6701d/0"
BOARD_FANS = [("Fan #1", 46, 920), ("Fan #2", 38, 710), ("Fan #3", 41, 760)]


def board(method, params):
    """The protected Windows service with three fans, for DEMO_BOARD=1."""
    if method == "cooling.sessions.status":
        return {"available": True, "active": False, "state": "idle", "jobs": [], "result": None, "error": None}
    if method == "cooling.background.get":
        return {"available": True, "channels": [], "apply": {}}
    if method == "cooling.channels.list":
        rows = [("control", "control", i, n, duty) for i, (n, duty, _) in enumerate(BOARD_FANS)]
        rows += [("fan", "fan", i, n, rpm) for i, (n, _, rpm) in enumerate(BOARD_FANS)]
        return [{"provider": "mainboard.lhm", "kind": kind, "name": name, "device": BOARD_BASE,
                 "control_available": kind == "control", "support": {"tier": "lhm_supported"},
                 "reading": {"id": f"{BOARD_BASE}/{path}/{i}", "value": value, "age_ms": 100}}
                for kind, path, i, name, value in rows]
    if method == "monitoring.sensors.list":
        return [{"provider": "mainboard.lhm", "device_id": "/amdcpu/0", "device_name": "CPU",
                 "sensor": {"id": "/amdcpu/0/temperature/2", "name": "Tctl", "unit": "°C", "value": wave(52, 9, 11),
                            "age_ms": 100}}]
    if method == "cooling.fancontrol.preview":
        # What the service answers for its own test file on this board.
        def fan(i, name, problem=None, notes=(), here=True, temperatures=None):
            control = f"{BOARD_BASE}/control/{i}"
            return {"fan": control, "name": name, "mode": None if problem else "curve", "problem": problem,
                    "notes": list(notes), "suggested_control_id": control if here else None,
                    "suggested_rpm_id": f"{BOARD_BASE}/fan/{i}" if here else None,
                    "temperatures": temperatures or {}, "curve": None}
        return {"fans": [fan(0, "Front", notes=["Speeds below 40 % were raised to 40 %"]), fan(1, "Rear"),
                         fan(7, "Side", "Temperature sensor /intelcpu/0/temperature/1 is not present here", here=False,
                             temperatures={"/intelcpu/0/temperature/1": None}),
                         fan(4, "AIO Pump", "Looks like a pump; pumps are not imported")],
                "unknown": ["Section CustomSensors is not imported"]}
    if method == "cooling.fancontrol.import":
        chosen = [f["control_id"] for f in params["fans"]]
        print(method, json.dumps({k: v for k, v in params.items() if k != "document"}), flush=True)
        return {"name": params["name"], "imported": chosen, "skipped": [], "unknown": [],
                "notes": ["Speeds below 40 % were raised to 40 %"], "not_ready": []}
    return None


def set_effect(device, change):
    own = device.setdefault("effects", {"effect": None, "span": "target", "zones": []})
    value = {"effect": change["effect"], "span": change.get("span", "target")}
    if "zone" not in change:
        own.update(value)
    else:
        own["zones"] = [z for z in own["zones"] if z["name"] != change["zone"]]
        if change["effect"]:
            own["zones"].append({"name": change["zone"], "leds": change["leds"]} | value)
    if not own["effect"] and not own["zones"]:
        del device["effects"]


def handle(conn):
    with conn:
        line = conn.makefile("rb").readline()
        request = json.loads(line)
        method, params, result = request["method"], request.get("params") or {}, None
        if os.environ.get("DEMO_BOARD") == "1":
            result = board(method, params)
        if result is not None:
            pass
        elif method == "devices.list":
            BY_ID["demo:fans"]["sensors"] = sensors()
            result = DEVICES + network_strips()
        elif method == "monitoring.sensors.list":
            result = [{"provider": "devices", "device_id": "demo:fans", "device_name": "iCUE LINK Hub", "sensor": s}
                      for s in sensors()]
        elif method == "devices.set_brightness" and params["id"] in BY_ID:
            BY_ID[params["id"]]["brightness"] = params["value"]
            result = True
        elif method == "devices.set_region" and params["id"] in BY_ID:
            BY_ID[params["id"]]["region"] = {k: params[k] for k in "xywh"}
            result = True
        elif os.environ.get("DEMO_HELD") == "1" and method == "diagnostics.get":
            result = forward_call(method) | {"hardware_held": True}
        elif method == "screen.monitors":
            result = [{"id": str(i), "label": n, "primary": i == 0, "x": 0, "y": 0, "width": w, "height": h}
                      for i, (n, w, h) in enumerate([("DELL U2723QE", 3840, 2160), ("LG 24GN600", 1920, 1080)])]
        elif method == "devices.set_orientation" and params["id"] in BY_ID:
            BY_ID[params["id"]]["orientation"] = {k: v for k, v in params.items() if k != "id"}
            result = True
        elif method == "device_effects.zones":
            result = FAN_ZONES if params["id"] == "demo:fans" else []
        elif method == "device_effects.set" and params["id"] in BY_ID:
            set_effect(BY_ID[params["id"]], params)
            result = True
        elif method == "device_effects.clear":
            result = {"cleared": sum(d.pop("effects", None) is not None for d in DEVICES)}
        elif FANS and method == "cooling.channels.list":
            result = fan_channels()[0]
        elif FANS and method == "cooling.bindings.get":
            result = fan_channels()[1]
        elif FANS and method == "cooling.hwmon.get":
            result = hwmon()
        elif (FANS or os.environ.get("DEMO_BOARD") == "1") and method == "onboarding.get":
            result = forward_call(method) | {"safety_acknowledged": True}
        elif HEADERS and method == "mainboard_rgb.get":
            result = MAINBOARD
        elif HEADERS and method == "mainboard_rgb.save":
            MAINBOARD["settings"] = params["settings"]
            print("mainboard_rgb.save", json.dumps(params), flush=True)
            result = {"saved": True, "released": 0}
        elif HEADERS and method == "mainboard_rgb.test":
            print("mainboard_rgb.test", json.dumps(params), flush=True)
            result = {"seconds": 6}
        elif HEADERS and method == "keyboard.reactive.get":
            reply = json.loads(forward(line))
            result = reply["result"]
            result["devices"] = [{"id": "demo:keyboard", "name": "K70 CORE", "connected": True,
                                  "keys": {str(i): i for i in range(4, 108)}, "layout": None}]
        elif HEADERS and method == "keyboard.reactive.preview":
            print("keyboard.reactive.preview", json.dumps(params), flush=True)
            result = True
        if result is None:
            conn.sendall(forward(line))
        else:
            conn.sendall(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}).encode() + b"\n")


if os.path.exists(DEMO):
    os.remove(DEMO)
with socket.socket(socket.AF_UNIX) as server:
    server.bind(DEMO)
    server.listen(32)
    while True:
        threading.Thread(target=handle, args=(server.accept()[0],), daemon=True).start()
