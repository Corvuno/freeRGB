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

## What this does not cover

- Real hardware. Simulated devices accept a frame at once, so USB/HID transfer
  time and the cost of vendor protocols and hardware modules are not included.
- The GUI, which is a separate process.
- Windows. The script reads `/proc` and runs on Linux only.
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
