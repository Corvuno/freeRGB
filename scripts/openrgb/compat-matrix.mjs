// SPDX-License-Identifier: MIT OR Apache-2.0
// Per-device OpenRGB compatibility matrix covering every detector transport.
// Usage: node scripts/openrgb/compat-matrix.mjs <openrgb-checkout> <40-hex-commit> [module-bin-dir]
// Needs the built modules (default target/debug): "implemented" means the
// module executable itself accepts the device, see module-acceptance.mjs.
// Writes docs/OPENRGB_COMPATIBILITY.md and docs/openrgb-compatibility.json.
// Manual status (hardware verification, native drivers, blockers) lives in
// scripts/openrgb/compat-overrides.json; nothing is ever promoted automatically.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { moduleAcceptance } from "./module-acceptance.mjs";

const [checkout, commit, binDir = "target/debug"] = process.argv.slice(2);
if (!checkout || !/^[0-9a-f]{40}$/.test(commit ?? "")) {
  console.error("usage: compat-matrix.mjs <openrgb-checkout> <40-hex-commit> [module-bin-dir]");
  process.exit(2);
}
const root = process.cwd();
const walk = (dir) => readdirSync(dir, { withFileTypes: true }).sort((x, y) => (x.name < y.name ? -1 : x.name > y.name ? 1 : 0)).flatMap((e) => {
  const p = join(dir, e.name);
  return e.isDirectory() ? walk(p) : [p];
});
const strip = (s) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");
const splitArgs = (t) => t.split(/,(?![^()]*\))/).map((s) => s.trim());

// Numeric constants: per family first, then global.
const defineRe = /#define\s+([A-Za-z_]\w*)\s+\(?\s*(0x[0-9A-Fa-f]+|\d+)\s*\)?/g;
const constRe = /\b(?:static\s+)?(?:const(?:expr)?\s+)?(?:unsigned\s+short|uint16_t|unsigned\s+int|int)\s+([A-Za-z_]\w*)\s*=\s*(0x[0-9A-Fa-f]+|\d+)\s*;/g;
const collect = (text, into) => {
  for (const re of [defineRe, constRe]) for (const m of text.matchAll(re)) if (!(m[1] in into)) into[m[1]] = Number(m[2]);
};
const globalConsts = {};
const allSources = walk(checkout).filter((p) => /\.(h|hpp|cpp|c)$/i.test(p) && !p.includes(`${"dependencies"}`));
for (const p of allSources) collect(strip(readFileSync(p, "utf8")), globalConsts);
const hex = (v) => (v === undefined ? null : v.toString(16).padStart(4, "0"));

const kinds = {
  HID: { re: /REGISTER_(?:DYNAMIC_)?HID_(?:WRAPPED_)?DETECTOR(?:_[A-Z]+)*\s*\(/, ids: [2, 3], transport: "USB HID" },
  WOOTING: { re: /REGISTER_WOOTING_DETECTOR\s*\(/, ids: [1, 2], transport: "USB HID" },
  SERIAL: { re: /REGISTER_USB_SERIAL_DETECTOR\s*\(/, ids: [2, 3], transport: "USB serial" },
  PCI: { re: /REGISTER_I2C_PCI_DETECTOR\s*\(/, ids: [2, 3, 4, 5], transport: "I2C/PCI (GPU)" },
  DRAM: { re: /REGISTER_I2C_DRAM_DETECTOR\s*\(/, ids: [], transport: "SMBus DRAM" },
  I2C: { re: /REGISTER_I2C_DETECTOR\s*\(/, ids: [], transport: "SMBus/I2C" },
  OTHER: { re: /REGISTER_(?:DYNAMIC_)?DETECTOR\s*\(/, ids: [], transport: "other (network/serial/OS)" },
};
const registerRe = /\b(REGISTER_[A-Z0-9_]*DETECTOR[A-Z0-9_]*)\s*\(([\s\S]*?)\)\s*;/g;

const overrides = JSON.parse(readFileSync(join(root, "scripts/openrgb/compat-overrides.json"), "utf8"));

// HID interfaces a detector matches. The macro suffix names the arguments after
// vid/pid (I interface, B bus, P usage page, U usage); what upstream leaves
// open is tried with common values.
const probesFor = (macro, args, ids, value) => {
  if (!/^[0-9a-f]{4}:[0-9a-f]{4}$/.test(ids ?? "")) return [];
  const [vid, pid] = ids.split(":").map((x) => parseInt(x, 16));
  const suffix = macro.match(/DETECTOR_([IBPU]+)$/)?.[1] ?? "";
  const given = Object.fromEntries([...suffix].map((c, i) => [c, value(args[4 + i] ?? "")]));
  const out = [];
  // DetectLightSaltControllers goes on only if the device calls itself so.
  const product = args[1] === "DetectLightSaltControllers" ? { product: "Light&Salt" } : {};
  // DetectAsusAuraCoreControllers tries every collection until one answers its feature
  // report. That is the one the Strix SCAR rows of the same product ID name.
  if (args[1]?.trim() === "DetectAsusAuraCoreControllers") Object.assign(given, { P: 0xff31, U: 0x79 });
  // REGISTER_WOOTING_DETECTOR leaves the usage page open, but DetectWootingControllers
  // selects the protocol by usage page: 0x1337 (V2) and 0xFF55 (V3). Probe both.
  const pages = given.P !== undefined ? [given.P] : [0, 1, 0xff00, ...(macro === "REGISTER_WOOTING_DETECTOR" ? [0x1337, 0xff55] : [])];
  // addLogitechLightsyncMouse1zone/2zone open usages 1 and 2 themselves.
  const usages = given.U !== undefined ? [given.U] : [0, 1, ...(/^DetectLogitechMouse/.test(args[1] ?? "") ? [2] : [])];
  for (const i of given.I !== undefined ? [given.I] : [0, 1, 2, 3])
    for (const page of pages)
      // Logitech keyboards register usage page 0xFF43 without a usage and then
      // open the collection with usage 0x0602 themselves (DetectLogitechKeyboardG815).
      for (const usage of given.U === undefined && page === 0xff43 ? [...usages, 0x0602] : usages)
        out.push({ vid, pid, interface: i, usage_page: page, usage, ...product });
  return out;
};

const devices = [];
const controllers = join(checkout, "Controllers");
for (const fam of readdirSync(controllers, { withFileTypes: true }).filter((e) => e.isDirectory())) {
  const files = walk(join(controllers, fam.name)).filter((p) => /\.(cpp|h|hpp|c|cc)$/i.test(p));
  const texts = files.map((p) => strip(readFileSync(p, "utf8")));
  const local = {};
  texts.forEach((t) => collect(t, local));
  const value = (expr, own = {}) => {
    const e = expr.replace(/[()\s]/g, "");
    if (/^(0x[0-9A-Fa-f]+|\d+)$/.test(e)) return Number(e);
    return own[e] ?? local[e] ?? globalConsts[e];
  };
  // One family can give a name such as LENOVO_USAGE a different value in each
  // detect file, so the registering file's own constants come first.
  const owned = new Map(texts.map((t) => {
    const own = {};
    collect(t, own);
    for (const m of t.matchAll(/\b([A-Z][A-Z0-9_]*(?:PAGE|USAGE))(?:\s*=\s*|[ \t]+)(0[xX][0-9A-Fa-f]+|\d+)/g)) own[m[1]] = Number(m[2]);
    return [t, own];
  }));
  for (const text of texts) for (const m of text.matchAll(registerRe)) {
    const [macro, body] = [m[1], m[2]];
    if (/DISABLED|BUS_DETECTOR/.test(macro)) continue;
    const kind = Object.entries(kinds).find(([, k]) => k.re.test(`${macro}(`));
    if (!kind) continue;
    const args = splitArgs(body);
    // Skip macro definitions that wrap REGISTER_* themselves.
    const line = text.slice(Math.max(0, m.index - 200), m.index).split("\n").pop();
    if (/##|^name$/.test(args[0]) || /#define/.test(line)) continue;
    const name = args[0].replace(/^"|"$/g, "").replace(/"\s*"/g, "") || args[0];
    const nums = kind[1].ids.map((i) => (args[i] === undefined ? undefined : value(args[i])));
    const any = (expr) => /ANY/.test(expr ?? "");
    let ids = null;
    if (kind[0] === "PCI") ids = nums.map(hex).join(":");
    else if (kind[1].ids.length) ids = `${hex(nums[0]) ?? "?"}:${any(args[kind[1].ids[1]]) ? "*" : hex(nums[1]) ?? "?"}`;
    devices.push({ name: /^[A-Z_]+$/.test(name) ? (globalConsts[name] ?? name) : name, family: fam.name, transport: kind[1].transport, macro, ids, probes: probesFor(macro, args, ids, (e) => value(e, owned.get(text))) });
  }
}

// Deduplicate identical name/family/ids (multiple interfaces of one device).
const seen = new Map();
for (const d of devices) {
  const key = `${d.family}|${d.name}|${d.ids}`;
  if (seen.has(key)) seen.get(key).probes.push(...d.probes);
  else seen.set(key, d);
}
const rows = [...seen.values()].sort((a, b) => a.family.localeCompare(b.family) || a.name.localeCompare(b.name));

const modules = Object.entries(await moduleAcceptance(root, binDir, rows.flatMap((d, key) => d.probes.map((i) => ({ key, interface: i })))));
rows.forEach((d) => delete d.probes);

// Mistakes in a module, as opposed to protocols that are simply not ported.
const problems = [];
for (const [name, m] of modules) {
  if (!m.serves) problems.push(`${name}: does not answer the module protocol (main.rs must call sdk::run)`);
  const accepted = new Set([...m.accepted].map((key) => rows[key].ids));
  for (const ids of m.listed) if (rows.some((d) => d.ids === ids) && !accepted.has(ids)) problems.push(`${name}: lists ${ids} but refuses every interface OpenRGB uses for it`);
}

const familyOverride = (fam) => overrides.families?.[fam];
for (const [key, d] of rows.entries()) {
  const ov = overrides.devices?.[d.ids] ?? null;
  const fo = familyOverride(d.family);
  const mod = modules.find(([, m]) => m.accepted.has(key))?.[0];
  // Two products can share an id (0483:5750); a module that accepts one of them
  // does not claim the other.
  const listing = modules.filter(([, m]) => m.listed.has(d.ids) && ![...m.accepted].some((k) => rows[k].ids === d.ids && rows[k].family !== d.family));
  const silent = listing.find(([, m]) => !m.serves)?.[0];
  const refusing = modules.find(([, m]) => m.rejected.has(key));
  if (ov) Object.assign(d, { implementation: ov.implementation, status: ov.status, functions: ov.functions ?? "", evidence: ov.evidence ?? "" });
  else if (mod) Object.assign(d, { implementation: `module:${mod}`, status: "implemented", functions: fo?.functions ?? "direct colour", evidence: "simulated tests" });
  else if (fo?.status) Object.assign(d, { implementation: fo.implementation ?? "", status: fo.status, functions: fo.functions ?? "", evidence: fo.evidence ?? "" });
  else if (silent) Object.assign(d, { implementation: `module:${silent}`, status: "blocked:module-not-started", functions: "", evidence: "module executable has no protocol loop" });
  else if (listing.length && !refusing) Object.assign(d, { implementation: `module:${listing[0][0]}`, status: "blocked:detector-mismatch", functions: "", evidence: "module lists the device but refuses the interface OpenRGB uses" });
  else Object.assign(d, { implementation: "", status: "not-implemented", functions: "", evidence: refusing ? `module:${refusing[0]}: ${refusing[1].rejected.get(key)}` : "" });
}

const byStatus = (list) => list.reduce((acc, d) => ((acc[d.status.split(":")[0]] = (acc[d.status.split(":")[0]] ?? 0) + 1), acc), {});
const transports = [...new Set(rows.map((d) => d.transport))].sort();
const statusCols = ["hardware-verified", "implemented", "blocked", "not-implemented"];
const summary = transports.map((t) => {
  const s = byStatus(rows.filter((d) => d.transport === t));
  return `| ${t} | ${rows.filter((d) => d.transport === t).length} | ${statusCols.map((c) => s[c] ?? 0).join(" | ")} |`;
}).join("\n");
const totals = byStatus(rows);
const families = [...new Set(rows.map((d) => d.family))];
const famTable = families.map((f) => {
  const list = rows.filter((d) => d.family === f);
  const s = byStatus(list);
  const impl = [...new Set(list.map((d) => d.implementation).filter(Boolean))].join(", ") || "—";
  return `| \`${f}\` | ${[...new Set(list.map((d) => d.transport))].join(", ")} | ${list.length} | ${statusCols.map((c) => s[c] ?? 0).join(" | ")} | ${impl} |`;
}).join("\n");
const esc = (s) => String(s ?? "").replace(/\|/g, "\\|");
const devTable = rows.map((d) => `| ${esc(d.name)} | \`${d.family}\` | ${d.transport} | ${d.ids ?? "dynamic"} | ${esc(d.implementation) || "—"} | ${esc(d.functions) || "—"} | ${d.status} |`).join("\n");

writeFileSync(join(root, "docs/openrgb-compatibility.json"), JSON.stringify({ openrgb_commit: commit, devices: rows }, null, 1) + "\n");
writeFileSync(join(root, "docs/OPENRGB_COMPATIBILITY.md"), `# OpenRGB compatibility matrix

GENERATED by \`scripts/openrgb/compat-matrix.mjs\` from OpenRGB commit \`${commit}\`; do not edit by hand.
Manual status lives in \`scripts/openrgb/compat-overrides.json\`. Goal: 100 % of OpenRGB devices.

Status meanings: **hardware-verified** = user-confirmed on real hardware (see DEVICES.md);
**implemented** = the module accepts the device, simulated/unit tests only; **blocked:<reason>** = known blocker
(\`module-not-started\`: the executable never answers the daemon; \`detector-mismatch\`: the module
lists the device but refuses the interface OpenRGB uses);
**not-implemented** = nothing yet. One row per unique detector (name, family, IDs); HID IDs are
\`vid:pid\`, GPU IDs \`ven:dev:subven:subdev\`. Detection-function-only families (SMBus, network)
have no static IDs.

Total: **${rows.length}** device entries in **${families.length}** families —
${statusCols.map((c) => `${c}: ${totals[c] ?? 0}`).join(", ")}.

## By transport

| Transport | Entries | Verified | Implemented | Blocked | Not implemented |
|---|---:|---:|---:|---:|---:|
${summary}

## By family

| Family | Transport | Entries | Verified | Implemented | Blocked | Not implemented | freeRGB implementation |
|---|---|---:|---:|---:|---:|---:|---|
${famTable}

## All devices

| Device | Family | Transport | IDs | freeRGB | Functions | Status |
|---|---|---|---|---|---|---|
${devTable}
`);
console.log(`${rows.length} entries, ${families.length} families`, totals);

// Set in CI for the pinned commit; a newer upstream may rename or drop rows.
if (process.env.MATRIX_STRICT && problems.length) {
  console.error(problems.join("\n"));
  process.exit(1);
}
