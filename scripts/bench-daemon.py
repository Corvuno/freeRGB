#!/usr/bin/env python3
"""Linux performance measurement of freergbd with simulated devices.

Starts a real daemon per device count, without hardware, and reports CPU time,
resident memory and the frame rate that reaches the devices. See
docs/PERFORMANCE.md. With --check the run fails if a limit is exceeded.
"""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

TARGET_FPS = 30
# Regression limits per device count: (CPU percent of one core, resident MiB).
# Several times the values in docs/PERFORMANCE.md, because CI runners differ.
LIMITS = {1: (40, 30), 10: (45, 32), 50: (60, 40)}
# The same with a different effect on every device.
OWN_EFFECT_LIMITS = {50: (60, 50)}
MIN_FPS = 27.0


def cpu_seconds(pid):
    # The command name may contain spaces; fields are counted after it.
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf('SC_CLK_TCK')


def resident_mib(pid):
    for line in Path(f'/proc/{pid}/status').read_text().splitlines():
        if line.startswith('VmRSS:'):
            return int(line.split()[1]) / 1024
    raise RuntimeError('VmRSS missing')


def measure(daemon, devices, warmup, seconds, own_effects=False):
    with tempfile.TemporaryDirectory(prefix='freergb-bench-') as tmp:
        root = Path(tmp)
        runtime = root / 'run'
        runtime.mkdir(mode=0o700)
        environment = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'),
                           XDG_DATA_HOME=str(root / 'data'), XDG_RUNTIME_DIR=str(runtime),
                           RUST_LOG='warn')

        def call(method, params=None):
            with socket.socket(socket.AF_UNIX) as s:
                s.settimeout(10)
                s.connect(str(runtime / 'freergb.sock'))
                request = dict(jsonrpc='2.0', id=1, method=method, params=params or {})
                s.sendall((json.dumps(request) + '\n').encode())
                reply = json.loads(s.makefile().readline())
                if 'error' in reply:
                    raise RuntimeError(f'{method}: {reply["error"]}')
                return reply['result']

        process = subprocess.Popen(
            [str(daemon), '--no-hardware', '--no-state', '--no-modules',
             '--virtual-devices', str(devices)], env=environment)
        try:
            deadline = time.monotonic() + 15
            while True:
                if process.poll() is not None:
                    raise RuntimeError('daemon exited during start')
                try:
                    call('daemon.version')
                    break
                except (FileNotFoundError, ConnectionRefusedError):
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(0.05)
            call('effects.set', dict(type='rainbow_wave', speed=0.2, scale=1.0))
            if own_effects:
                for n, device in enumerate(call('devices.list')):
                    call('device_effects.set', dict(id=device['info']['id'], effect=dict(
                        type='rainbow_wave', speed=0.2 + n / 100, scale=1.0)))
            time.sleep(warmup)

            def frames():
                listed = call('devices.list')
                if len(listed) != devices:
                    raise RuntimeError(f'expected {devices} devices, got {len(listed)}')
                return {d['info']['id']: d['frames'] for d in listed}

            before, cpu_before, start = frames(), cpu_seconds(process.pid), time.monotonic()
            time.sleep(seconds)
            after, cpu_after, end = frames(), cpu_seconds(process.pid), time.monotonic()
            memory = resident_mib(process.pid)
            call('daemon.shutdown')
            process.wait(timeout=15)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
        elapsed = end - start
        return dict(devices=devices,
                    cpu_percent=100 * (cpu_after - cpu_before) / elapsed,
                    memory_mib=memory,
                    # The slowest device, so one starved worker is not averaged away.
                    fps=min(after[i] - before[i] for i in after) / elapsed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('daemon', type=Path, help='path to a release build of freergbd')
    parser.add_argument('--seconds', type=float, default=5, help='measurement window')
    parser.add_argument('--warmup', type=float, default=2, help='settling time before it')
    parser.add_argument('--check', action='store_true', help='fail when a limit is exceeded')
    args = parser.parse_args()
    if sys.platform != 'linux':
        raise SystemExit('This measurement reads /proc and runs on Linux only.')

    failures = []
    print('devices  CPU % of one core  memory MiB  slowest device fps')
    runs = [(devices, False, limits) for devices, limits in LIMITS.items()]
    runs += [(devices, True, limits) for devices, limits in OWN_EFFECT_LIMITS.items()]
    for devices, own_effects, (max_cpu, max_memory) in runs:
        if own_effects:
            print('A different effect on every device:')
        r = measure(args.daemon.resolve(), devices, args.warmup, args.seconds, own_effects)
        print(f'{devices:7}  {r["cpu_percent"]:17.1f}  {r["memory_mib"]:10.1f}  {r["fps"]:18.1f}',
              flush=True)
        if r['cpu_percent'] > max_cpu:
            failures.append(f'{devices} devices: CPU {r["cpu_percent"]:.1f} % > {max_cpu} %')
        if r['memory_mib'] > max_memory:
            failures.append(f'{devices} devices: memory {r["memory_mib"]:.1f} MiB > {max_memory} MiB')
        if r['fps'] < MIN_FPS:
            failures.append(f'{devices} devices: {r["fps"]:.1f} fps < {MIN_FPS} of {TARGET_FPS}')
    if args.check and failures:
        raise SystemExit('Performance regression:\n' + '\n'.join(failures))


if __name__ == '__main__':
    main()
