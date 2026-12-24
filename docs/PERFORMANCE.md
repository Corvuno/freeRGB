# Performance

How much the background service `freergbd` costs with 1, 10 and 50 simulated
devices, and how CI notices when that gets clearly worse.

## Results

Measured 2026-12-22 with a release build. Three runs, each with 10 s warm-up and
a 30 s window; the table gives the range.

| Devices | CPU (% of one core) | Resident memory (MiB) | Frames per second per device |
|---:|---:|---:|---:|
| 1 | 6.9–7.5 | 10.3–10.7 | 29.8 |
| 10 | 8.2–8.5 | 10.8–11.0 | 29.8 |
| 50 | 11.9–12.4 | 12.1–12.3 | 29.8 |

Machine: cloud VM, 4 vCPUs (Intel Xeon, 2.30 GHz), 16 GB RAM, Ubuntu 24.04.
Target frame rate: 30. Effect: `rainbow_wave`. Each device: a strip of 100 LEDs.

With a different effect on each of the 50 devices (one run, 3 s warm-up, 8 s
window, same kind of machine) the daemon used 13.6 % of one core and 22 MiB,
compared with 12.4 % and 12.3 MiB for 50 devices with one shared effect in the
same session. Effects of single devices compute only the pixels their LEDs show;
the memory is one canvas per different effect.

Most of the CPU time does not depend on the number of devices: going from 1 to
50 devices adds about 5 % of one core.

## Memory of the service and the window

Measured 2026-12-23 with a release build of 0.1.0-beta.9 (commit 9569820) on the
same kind of cloud VM, without a GPU, in Xvfb at 1280x850. One virtual device, no
modules. Resident memory (`VmRSS`) 15 s after the window opened, three runs.

| Process | Resident memory (MiB) |
|---|---:|
| `freergbd` | 10.0-11.4 |
| `freergb-gui`, software renderer (`FREERGB_SOFTWARE_RENDERER=1`) | 43.5-44.1 |
| `freergb-gui`, default renderer on emulated graphics (llvmpipe) | 168.5-191.9 |

The last row mostly measures the emulated graphics driver. The default renderer
on a real GPU was not measured. It was the default on every system up to beta.10,
so do not quote the 44 MiB of the software renderer as what the window needs.

### One Windows PC

One reading of beta.10 on a desktop PC with an ASUS PRIME X870-P WIFI, 2026-12-23:
the memory column of Task Manager, window open.

| Process | Memory (MiB) |
|---|---:|
| `freergb-gui` | 133.9 |
| `freergb-mainboard` (as SYSTEM) | 39.8 |
| `freergbd` | 33.8 |
| `freergb-mainboard-service` | 12.3 |
| `freergb-mainboard` (as the user) | 9.7 |
| five `conhost` | 4.2 |
| `freergb-tray` | 1.6 |
| second `freergbd` | 1.1 |
| two hardware modules | 0.8 |
| **All together** | **237.2** |

Most of the window's memory came from drawing it with OpenGL, which loads the graphics
driver into the process. After beta.10 the software renderer is the default on Windows
(`FREERGB_SOFTWARE_RENDERER=0` returns to OpenGL). `scripts/smoke-gui.ps1` measures it
on a Windows CI runner without a graphics card, with one virtual device, no modules and
the lighting page open (private working set, 2026-12-23):

| State | `freergb-gui` (MiB) | CPU (% of one core) | `freergbd` (MiB) |
|---|---:|---:|---:|
| open, previews at 60 pictures a second | 11.4 | 20 | 2.3 |
| minimised | 10.8 | 0 | 2.2 |

The background processes hand back the memory only their start needed, `freergbd` after
30 s and the .NET motherboard helpers after 30 snapshots. In a test process of the
helpers' code (`providers/mainboard/tests/BrokerTests.cs`, 300 simulated sensors, same
runner, 2026-12-24) the working set, shared pages included, was 9.4 MB after that
instead of 31.5 MB and stayed there for 90 more snapshots. Reserved memory hardly
changed (28.2 instead of 29.5 MB). `freergbd` took 1.6 MiB.

A PC with real devices needs more, above all in the background processes; the new
renderer has not been measured on one yet. CI fails when the open window takes more
than 30 MiB.

## What this does not cover

- Real hardware. Simulated devices accept a frame at once, so USB/HID transfer
  time and the cost of vendor protocols and hardware modules are not included.
- The GUI, which is a separate process (memory: see above).
- Windows, apart from the section above. The script reads `/proc` and runs on Linux only.
- Audio, screen and marketplace effects.
- Other programs. OpenRGB, SignalRGB and FanControl have not been measured here,
  so these numbers support no comparison with them.

## Run it

```bash
cargo build -p freergb-daemon --bin freergbd --release --locked
python3 scripts/bench-daemon.py target/release/freergbd --seconds 30 --warmup 10
```

The daemon runs with `--no-hardware`, without saved state and on its own socket,
so a running freeRGB is not touched.

## CI check

The Ubuntu job runs `scripts/bench-daemon.py --check` on its release build with
a 5 s window, which adds about half a minute. It fails when:

| Devices | CPU above (% of one core) | Memory above (MiB) | Slowest device below (fps) |
|---:|---:|---:|---:|
| 1 | 40 | 30 | 27 |
| 10 | 45 | 32 | 27 |
| 50 | 60 | 40 | 27 |
| 50, each with its own effect | 60 | 50 | 27 |

The CPU and memory limits are several times the measured values, because runners
differ in speed. They catch large regressions, such as a busy loop, a leak of
many megabytes or a device that no longer keeps up, not a slowdown of a few
percent. For smaller changes, run the script before and after on the same
machine. When a change makes the daemon more expensive on purpose, update the
limits in the script and both tables here.
