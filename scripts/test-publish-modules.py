#!/usr/bin/env python3
"""Runs scripts/publish-modules.sh against a simulated GitHub release.

After every single change to the release, an app that reads it must find either
no catalog (it then keeps its cached one) or a catalog with its own signature
and all packages.
"""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "publish-modules.sh"


def gh(state_file, args):
    """The few gh calls the script makes, on a JSON file."""
    state = json.loads(state_file.read_text())
    assets = state["assets"]

    def commit():
        names = [a["name"] for a in assets]
        assert len(names) == len(set(names)), f"duplicate file: {names}"
        state["steps"] += 1
        by = {a["name"]: a["data"] for a in assets}
        if "catalog.json" in by:
            catalog = json.loads(by["catalog.json"])
            assert by.get("catalog.json.sig") == f"sig {catalog['sequence']}", "wrong signature visible"
            missing = [n for n in catalog["files"] if n not in by]
            assert not missing, f"packages missing: {missing}"
        if state["steps"] == state["fail_at"]:
            state_file.write_text(json.dumps(state))
            sys.exit("simulated failure")

    if args[:2] == ["release", "view"]:
        print(1)
    elif args[:2] == ["release", "upload"]:
        for path in map(Path, args[3:]):
            state["next"] += 1
            assets.append({"id": state["next"], "name": path.name, "data": path.read_text()})
            commit()
    elif "PATCH" in args:
        number = int(args[3].rsplit("/", 1)[1])
        next(a for a in assets if a["id"] == number)["name"] = args[args.index("-f") + 1].removeprefix("name=")
        commit()
    elif "DELETE" in args:
        number = int(args[3].rsplit("/", 1)[1])
        assets[:] = [a for a in assets if a["id"] != number]
        commit()
    else:
        for a in assets:
            print(a["id"], a["name"], "sha256:" + hashlib.sha256(a["data"].encode()).hexdigest(), sep="\t")
    state_file.write_text(json.dumps(state))


def release(sequence, files):
    data = {name: name for name in files}
    data["catalog.json"] = json.dumps({"sequence": sequence, "files": files})
    data["catalog.json.sig"] = f"sig {sequence}"
    return data


def main():
    old = ["freergb-module-a-1.zip", "freergb-module-b-1.zip"]
    new = ["freergb-module-a-2.zip", "freergb-module-b-1.zip", "freergb-module-c-1.zip"]
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        state_file, dist, bin_dir = tmp / "state.json", tmp / "dist", tmp / "bin"
        dist.mkdir()
        bin_dir.mkdir()
        for name, data in release(2, new).items():
            (dist / name).write_text(data)
        fake = bin_dir / "gh"
        fake.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{Path(__file__).resolve()}" gh "{state_file}" "$@"\n')
        fake.chmod(0o755)
        env = dict(os.environ, PATH=f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
                   GITHUB_REPOSITORY="o/r", CATALOG_GRACE_SECONDS="0")

        def start(files, fail_at=0):
            assets = [{"id": i, "name": n, "data": d} for i, (n, d) in enumerate(files.items(), 10)]
            state_file.write_text(json.dumps({"assets": assets, "next": 100, "steps": 0, "fail_at": fail_at}))

        def publish():
            return subprocess.run([str(SCRIPT), str(dist)], env=env, text=True, capture_output=True)

        def check(done, expected):
            assert done.returncode == 0, done.stdout + done.stderr
            state = json.loads(state_file.read_text())
            assert {a["name"]: a["data"] for a in state["assets"]} == expected
            return state["steps"]

        final = {**release(1, old), **release(2, new)}
        start({})
        check(publish(), release(2, new))
        start(release(1, old))
        steps = check(publish(), final)
        # Interrupted after any step, the next run finishes the job.
        for step in range(1, steps + 1):
            start(release(1, old), fail_at=step)
            assert publish().returncode != 0, step
            state = json.loads(state_file.read_text())
            state.update(fail_at=0)
            state_file.write_text(json.dumps(state))
            check(publish(), final)
        # A published package is never replaced, and the limit holds.
        start({**release(1, old), "freergb-module-c-1.zip": "other"})
        assert "other contents" in publish().stderr
        start({**release(1, old), **{f"freergb-module-x-{i}.zip": "x" for i in range(446)}})
        assert "limit 450" in publish().stderr
    print(f"PASS: {steps} release changes, each also interrupted")


if __name__ == "__main__":
    if sys.argv[1:2] == ["gh"]:
        gh(Path(sys.argv[2]), sys.argv[3:])
    else:
        main()
