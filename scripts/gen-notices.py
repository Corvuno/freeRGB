#!/usr/bin/env python3
"""Generate the third-party notices from the locked dependency graph.

THIRD_PARTY_NOTICES.md covers the application, packaging/modules/
THIRD_PARTY_NOTICES.md the downloadable hardware modules (it is packed into
every module package).

Rust: `cargo metadata --locked` for the root workspace, filtered to the shipped
target platforms, following normal dependency edges only (no dev or build
dependencies). Crates that live in this repository (except vendor/) are the
project itself and are not listed. Crates that ship no license file take the
upstream text from packaging/licenses/crates/<crate>.txt, where one is needed.

This is an engineering inventory, not legal advice or a compliance statement.

Usage:
  python scripts/gen-notices.py            # rewrite both files
  python scripts/gen-notices.py --check    # exit 1 if a file is out of date
  python scripts/gen-notices.py --sbom     # also refresh docs/legal/SBOM.cdx.json
"""
import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY_NOTICES.md"
SBOM = ROOT / "docs/legal/SBOM.cdx.json"
PLATFORMS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
MODULES_OUT = ROOT / "packaging/modules/THIRD_PARTY_NOTICES.md"
LICENSE_NAMES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE", "AUTHORS", "OFL", "UFL")
LICENSE_DIRS = {"license", "licenses", "licence", "licences", "fonts", "third_party", "third-party"}
CRATE_TEXTS = ROOT / "packaging/licenses/crates"
# Files compiled into the GUI and the setup program (crates/freergb-ui).
ASSETS = [
    ("Inter typeface", "OFL-1.1", "https://github.com/rsms/inter", ROOT / "crates/freergb-ui/fonts/Inter-OFL.txt"),
    ("Lucide icons", "ISC", "https://lucide.dev", ROOT / "crates/freergb-ui/ui/icons/LICENSE"),
]


def run_metadata(manifest, platform):
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", platform,
         "--manifest-path", str(manifest)],
        check=True, capture_output=True, text=True, cwd=ROOT,
    ).stdout
    return json.loads(out)


def is_license_file(name):
    upper = name.upper()
    return any(upper == base or upper.startswith(base + "-") or upper.startswith(base + ".")
               or upper.startswith(base + "_") for base in LICENSE_NAMES)


def read_text(path):
    return path.read_bytes().decode("utf-8", errors="replace").replace("\r\n", "\n").strip("\n")


def rust_packages(member_prefix):
    """Return {(name, version, source): info} for the shipped normal-dependency closure."""
    found = {}
    for platform in PLATFORMS:
        meta = run_metadata(ROOT / "Cargo.toml", platform)
        pkgs = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        roots = []
        for pid in meta["workspace_members"]:
            rel = Path(pkgs[pid]["manifest_path"]).resolve().relative_to(ROOT).as_posix()
            if rel.startswith(member_prefix):
                roots.append(pid)
        seen, stack = set(), list(roots)
        while stack:
            pid = stack.pop()
            if pid in seen:
                continue
            seen.add(pid)
            for dep in nodes[pid]["deps"]:
                if any(k["kind"] is None for k in dep["dep_kinds"]):
                    stack.append(dep["pkg"])
        for pid in seen:
            pkg = pkgs[pid]
            manifest_dir = Path(pkg["manifest_path"]).resolve().parent
            try:
                rel = manifest_dir.relative_to(ROOT).as_posix()
            except ValueError:
                rel = None
            if rel is not None and not rel.startswith("vendor/") and pkg["source"] is None:
                continue  # this project's own crate
            key = (pkg["name"], pkg["version"], pkg["source"] or "path:" + str(rel))
            info = found.setdefault(key, {
                "name": pkg["name"], "version": pkg["version"],
                "license": pkg["license"] or "",
                "license_file": pkg.get("license_file"),
                "authors": pkg["authors"], "repository": pkg["repository"] or pkg["homepage"] or "",
                "dir": manifest_dir, "source": pkg["source"] or "path", "platforms": set(),
            })
            info["platforms"].add(platform)
    return sorted(found.values(), key=lambda p: (p["name"].lower(), p["version"]))


def crate_texts(info):
    """License-like files at the top of the crate directory (plus manifest license_file)."""
    files = []
    d = info["dir"]
    if d.is_dir():
        for child in sorted(d.iterdir()):
            if child.is_file() and is_license_file(child.name):
                files.append(child)
            elif child.is_dir() and child.name.lower() in LICENSE_DIRS:
                files += [f for f in sorted(child.iterdir())
                          if f.is_file() and f.suffix.lower() in ("", ".txt", ".md")]
        lf = info.get("license_file")
        if lf and (d / lf).is_file() and (d / lf) not in files:
            files.append(d / lf)
    if not files and (CRATE_TEXTS / (info["name"] + ".txt")).is_file():
        return [("upstream", read_text(CRATE_TEXTS / (info["name"] + ".txt")))]
    return [(f.relative_to(d).as_posix(), read_text(f)) for f in files]


def anchor(h):
    return "text-" + h[:10]


def cell(s):
    return (s or "").replace("|", "\\|").replace("\n", " ").strip()


APP_INTRO = [
    "This file lists third-party components that are linked into or bundled with",
    "freeRGB binaries and installers, with their declared licenses and the license",
    "texts shipped in each package. It is generated from `Cargo.lock`",
    "(`cargo metadata --locked`, normal dependencies only, targets",
    "`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`,",
    "`aarch64-unknown-linux-gnu`).",
]
MODULES_INTRO = [
    "This file lists the third-party Rust crates that freeRGB's downloadable",
    "hardware modules are built with. One list covers all modules, so a single",
    "module may use fewer of them. The module itself is licensed as stated in",
    "`COPYING` and `PROVENANCE.md`. It also contains freeRGB's own",
    "`freergb-module-api` and `freergb-core` (MIT OR Apache-2.0,",
    "https://github.com/leotrax3d/freeRGB).",
]
APP_NOT_COVERED = [
    "## Not covered", "",
    "- Libraries linked from the host system on Linux (for example udev, X11, Wayland",
    "  and PulseAudio client libraries). They are separate packages supplied by the",
    "  distribution; the Debian package declares them as dependencies.",
    "- The LibreHardwareMonitor runtime and its NuGet dependencies, bundled by the",
    "  Windows installer build with its own notices (see `packaging/windows/`).",
    "- Downloadable hardware modules (GPL-2.0-or-later or GPL-2.0-only). They are not part of the",
    "  installer; see `SOURCE_OFFER.md` and each module's `PROVENANCE.md`.",
    "- Build tools and dev dependencies.",
    "- The vendored `glib` backport under `vendor/glib` is listed with the Rust",
    "  crates above and also installed as `licenses/glib-LICENSE.txt` on Windows.",
]


def render(rust, intro, assets=(), not_covered=()):
    texts = {}  # sha -> (text, [users])

    def register(user, name_text):
        refs = []
        for fname, text in name_text:
            h = hashlib.sha256(text.encode("utf-8")).hexdigest()
            texts.setdefault(h, (text, []))[1].append(user)
            refs.append((fname, h))
        return refs

    lines = [
        "# Third-party notices",
        "",
        "<!-- Generated by scripts/gen-notices.py. Do not edit by hand. -->",
        "",
        *intro,
        "",
        "Status: engineering inventory for review. It is not legal advice and makes no",
        "statement that every obligation is met. Declared license strings come from",
        "package metadata and were not independently verified.",
    ]
    if not_covered:
        lines += ["Components not covered by this generator are listed under", "[Not covered](#not-covered).", "",
                  "freeRGB's own license is in `LICENSE-MIT` and `LICENSE-APACHE`; see `NOTICE`."]
    lines += [
        "",
        f"## Rust crates ({len(rust)})",
        "",
        "| Crate | Version | License | Authors | Repository | License texts |",
        "|---|---|---|---|---|---|",
    ]
    rust_missing = []
    for p in rust:
        refs = register(f"{p['name']} {p['version']}", crate_texts(p))
        if not refs:
            rust_missing.append(p)
        links = ", ".join(f"[{cell(f)}](#{anchor(h)})" for f, h in refs) or "none in package"
        authors = "; ".join(a.split("<")[0].strip() for a in p["authors"]) or "(not declared)"
        lines.append(f"| {cell(p['name'])} | {p['version']} | {cell(p['license']) or 'NOT DECLARED'} | "
                     f"{cell(authors)} | {cell(p['repository'])} | {links} |")
    if assets:
        lines += ["", "## Fonts and icons", "", "| Component | License | Source | License text |", "|---|---|---|---|"]
        for name, lic, url, path in assets:
            (fname, h), = register(name, [(path.name, read_text(path))])
            lines.append(f"| {name} | {lic} | {url} | [{fname}](#{anchor(h)}) |")
    if not_covered:
        lines += ["", *not_covered]
    if rust_missing:
        apache = next((h for h, (text, _) in texts.items() if "Apache License" in text[:200]), None)
        lines += ["", "### Crates without a license file in the package", "",
                  "These crates ship no license file. All of them offer the Apache License 2.0;",
                  f"freeRGB uses them under it ([text](#{anchor(apache)})).", ""]
        for p in rust_missing:
            if "Apache-2.0" not in p["license"]:
                sys.exit(f"{p['name']} {p['version']} ({p['license']}) ships no license text; "
                         f"add packaging/licenses/crates/{p['name']}.txt")
            lines.append(f"- {p['name']} {p['version']} ({p['license']})")

    lines += ["", "## License texts", "",
              "Identical texts are printed once, followed by the packages that carry them.", ""]
    order = sorted(texts.items(), key=lambda kv: (sorted(kv[1][1])[0].lower(), kv[0]))
    for h, (text, users) in order:
        users = sorted(set(users), key=str.lower)
        lines += [f'<a id="{anchor(h)}"></a>', "", f"### {users[0]}" + (f" and {len(users) - 1} more" if len(users) > 1 else ""),
                  "", "Applies to: " + ", ".join(users), "", "~~~text", text, "~~~", ""]
    return "\n".join(lines).rstrip("\n") + "\n"


def sbom_update(rust):
    sbom = json.loads(SBOM.read_text(encoding="utf-8"))
    rust_lic = {(p["name"], p["version"]): p["license"] for p in rust if p["license"]}
    filled = 0
    for comp in sbom["components"]:
        eco = next((x["value"] for x in comp.get("properties", []) if x["name"] == "freergb:ecosystem"), "")
        lic = {"cargo": rust_lic}.get(eco, {}).get((comp["name"], comp.get("version")))
        if not lic:
            continue
        names = [x["name"] for x in comp["properties"]]
        if "freergb:in_shipped_normal_graph" not in names:
            comp["properties"].append({"name": "freergb:in_shipped_normal_graph", "value": "true"})
        if comp.get("licenses"):
            continue
        comp["licenses"] = [{"expression": lic}]
        for prop in comp["properties"]:
            if prop["name"] == "freergb:license_review":
                prop["value"] = "declared in Cargo package metadata (cargo metadata --locked); text not verified by a lawyer"
        filled += 1
    note = ("INCOMPLETE build/payload SBOM; lockfile and manifest inventory over 14 branches and 5 tags; "
            "dev/platform alternatives included; transitive NuGet/system/runtime dependencies incomplete; "
            "no resolved dependency edges. Cargo and npm licenses are filled from package metadata where the "
            "component is in the shipped normal-dependency graph (freergb:in_shipped_normal_graph); "
            "licence texts are in THIRD_PARTY_NOTICES.md; declared licences are not independently verified")
    for prop in sbom["metadata"]["properties"]:
        if prop["name"] == "freergb:completeness":
            prop["value"] = note
    with SBOM.open("w", encoding="utf-8", newline="\n") as fh:
        fh.write(json.dumps(sbom, indent=2, ensure_ascii=False))
    return filled


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--sbom", action="store_true", help="fill NOASSERTION cargo licenses in docs/legal/SBOM.cdx.json")
    args = ap.parse_args()
    rust, modules = rust_packages("crates/"), rust_packages("modules/")
    outputs = [(OUT, render(rust, APP_INTRO, ASSETS, APP_NOT_COVERED), len(rust)),
               (MODULES_OUT, render(modules, MODULES_INTRO), len(modules))]
    for path, content, count in outputs:
        name = path.relative_to(ROOT).as_posix()
        if not args.check:
            path.write_text(content, encoding="utf-8", newline="\n")
            print(f"wrote {name}: {count} crates")
        elif not path.exists() or path.read_text(encoding="utf-8") != content:
            print(f"{name} is out of date; run scripts/gen-notices.py", file=sys.stderr)
            return 1
        else:
            print(f"{name} is up to date")
    if args.sbom and not args.check:
        print(f"SBOM: filled {sbom_update(rust)} license fields")
    return 0


if __name__ == "__main__":
    sys.exit(main())
