// SPDX-License-Identifier: MIT OR Apache-2.0
// Asks every built hardware module which devices it accepts, over the same
// stdin/stdout protocol the daemon uses. No device is opened: only `hello`
// and `identify` are sent.
import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join } from "node:path";

const TIMEOUT_MS = 30_000;
const exe = process.platform === "win32" ? ".exe" : "";

const hex = (v) => (typeof v === "number" ? v.toString(16) : v.toLowerCase()).padStart(4, "0");

const run = (path, args, input) => new Promise((resolve, reject) => {
  const child = spawn(path, args, { stdio: ["pipe", "pipe", "inherit"], timeout: TIMEOUT_MS });
  const chunks = [];
  child.stdout.on("data", (c) => chunks.push(c));
  child.on("error", reject);
  child.on("close", (code, signal) => (signal ? reject(new Error(`${path}: ${signal}`)) : resolve(Buffer.concat(chunks).toString("utf8"))));
  child.stdin.on("error", () => {}); // a module without a protocol loop exits before reading
  child.stdin.end(input);
});

// `module-tool pack` reads --list-devices as a list of catalog device matches
// and rejects anything else, so a module printing another shape cannot be released.
const MATCH_KEYS = new Set(["name", "kind", "vid", "pid", "interface", "usage_page", "usage"]);
const checkList = (name, list) => {
  const ok = Array.isArray(list) && list.every((d) => typeof d.name === "string" && typeof d.kind === "string" && Number.isInteger(d.vid) && Number.isInteger(d.pid) && Object.keys(d).every((k) => MATCH_KEYS.has(k)));
  if (!ok) throw new Error(`${name}: --list-devices does not print a list of catalog device matches`);
};

// probes: [{ key, interface }]. Returns, per module id:
//   serves    the executable answers `hello`
//   accepted  keys the module supports
//   rejected  key -> reason, for devices it knows but refuses
//   listed    "vid:pid" printed by --list-devices
export async function moduleAcceptance(root, binDir, probes) {
  const names = readdirSync(join(root, "modules")).sort().filter((m) => {
    const manifest = join(root, "modules", m, "Cargo.toml");
    return existsSync(manifest) && /name\s*=\s*"freergb-module-/.test(readFileSync(manifest, "utf8"));
  });
  const input = [{ v: 1, id: 0, method: "hello" }, ...probes.map((p, i) => ({ v: 1, id: i + 1, method: "identify", params: { interface: p.interface } }))]
    .map((r) => JSON.stringify(r)).join("\n") + "\n";
  const result = {};
  const queue = [...names];
  const worker = async () => {
    for (let name; (name = queue.shift()); ) {
      const path = join(binDir, `freergb-module-${name}${exe}`);
      if (!existsSync(path)) throw new Error(`${path} is missing; build the modules first`);
      const lines = (await run(path, [], input)).split("\n").filter(Boolean).map((l) => JSON.parse(l));
      const entry = { serves: lines.length > 0, accepted: new Set(), rejected: new Map(), listed: new Set() };
      if (entry.serves) {
        if (lines.length !== probes.length + 1) throw new Error(`${name}: ${lines.length} answers to ${probes.length + 1} requests`);
        for (const { id, result: r } of lines.slice(1)) {
          const { key } = probes[id - 1];
          if (r?.supported) entry.accepted.add(key);
          else if (r?.model) entry.rejected.set(key, r.reason ?? "");
        }
        for (const key of entry.accepted) entry.rejected.delete(key);
      }
      const list = JSON.parse((await run(path, ["--list-devices"], "")) || "null");
      checkList(name, list);
      for (const d of list) entry.listed.add(`${hex(d.vid)}:${hex(d.pid)}`);
      result[name] = entry;
    }
  };
  await Promise.all(Array.from({ length: availableParallelism() }, worker));
  return Object.fromEntries(names.map((n) => [n, result[n]]));
}
