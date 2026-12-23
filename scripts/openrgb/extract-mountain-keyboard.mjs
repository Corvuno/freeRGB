// SPDX-License-Identifier: MIT OR Apache-2.0
// Extracts the Mountain Everest LED map (keys, numpad, edge lights) from OpenRGB.
// Usage: node scripts/openrgb/extract-mountain-keyboard.mjs <openrgb-dir> <commit>
import fs from "node:fs";
import path from "node:path";

const root = process.argv[2] ?? "openrgb";
const commit = process.argv[3] ?? "unknown";
const source = fs.readFileSync(
  path.join(root, "Controllers/MountainKeyboardController/RGBController_MountainKeyboard.cpp"),
  "utf8",
);
const keyNames = new Map(
  [...fs.readFileSync(path.join(root, "RGBController/RGBControllerKeyNames.cpp"), "utf8")
    .matchAll(/(KEY_EN_\w+)\s*(?:\[\])?\s*=\s*("(?:[^"\\]|\\.)*")/g)].map((m) => [m[1], JSON.parse(m[2])]),
);

const body = (pattern) => {
  const match = source.match(pattern);
  if (!match) throw new Error(`not found: ${pattern}`);
  return match[1].replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, "");
};
const items = (text) => text.split(",").map((s) => s.replace(/[{}\s]/g, "")).filter(Boolean);
// IDX_KEY_EN_* enumerators count up from zero: the enumerator is the wire index.
const wire = new Map(
  items(body(/enum\s*\{(\s*IDX_KEY_EN_ESCAPE[\s\S]*?)\};/)).map((s, i) => [s.split("=")[0], i]),
);
const led = items(body(/led_names\[[^\]]*\]\s*=\s*\{([\s\S]*?)\};/));
const lut = (name) => items(body(new RegExp(`${name}\\[[^\\]]*\\]\\s*=\\s*\\{([\\s\\S]*?)\\};`)));
const grid = (name, width) => {
  const cells = items(body(new RegExp(`${name}\\[[^\\]]*\\]\\[[^\\]]*\\]\\s*=\\s*\\{([\\s\\S]*?)\\};`)));
  const at = new Map();
  cells.forEach((c, i) => c !== "NA" && at.set(Number(c), [i % width, Math.floor(i / width)]));
  return at;
};

// One shared grid: main board x 1..19, its edge at 0 and 20, numpad 22..25 with
// its edge at 21 and 26; y 0 and 7 are the top and bottom edge lights.
const keys = [];
const addKeys = (lutName, gridName, width, x0) => {
  const at = grid(gridName, width);
  lut(lutName).forEach((id, i) => {
    const index = wire.get(id);
    const name = keyNames.get(led[index]);
    if (index === undefined || !name) throw new Error(`unknown key ${id}`);
    const [x, y] = at.get(i);
    keys.push([name, index, x + x0, y + 1]);
  });
};
addKeys("matrix_tkl_map_lut", "matrix_tkl_map", 19, 1);
addKeys("matrix_num_map_lut", "matrix_num_map", 4, 22);

const edges = [];
const addEdges = (lutName, gridName, width, label, x0, span) => {
  const at = grid(gridName, width);
  lut(lutName).forEach((id, i) => {
    const [x, y] = at.get(i);
    const row = y === 0 ? 0 : y === 5 ? 7 : y + 1;
    const column = x === 0 ? 0 : x === width - 1 ? span + 1 : 1 + Math.round(((x - 1) * (span - 1)) / (width - 3));
    edges.push([`${label} LED ${i + 1}`, Number(id.replace("IDX_EDGE_", "")), column + x0, row]);
  });
};
addEdges("matrix_edge_tkl_map_lut", "matrix_edge_tkl_map", 14, "Keyboard Edge", 0, 19);
addEdges("matrix_edge_numpad_map_lut", "matrix_edge_numpad_map", 5, "Numpad Edge", 21, 4);

for (const [label, table, count, limit] of [["keys", keys, 104, 126], ["edge lights", edges, 46, 46]]) {
  const used = new Set(table.map((r) => r[1]));
  if (table.length !== count || used.size !== count || Math.max(...used) >= limit)
    throw new Error(`unexpected ${label}: ${table.length}`);
}
const rows = (table) =>
  table.map(([n, w, x, y]) => `    (${JSON.stringify(n)}, ${w}, ${x}, ${y}),`).join("\n");
fs.writeFileSync(
  new URL("../../modules/mountain-keyboard/src/layout_table.rs", import.meta.url),
  `// SPDX-License-Identifier: GPL-2.0-or-later
// Generated from OpenRGB ${commit} by scripts/openrgb/extract-mountain-keyboard.mjs.
/// LED name, wire index, x, y.
pub type Entry = (&'static str, usize, u16, u16);
/// Main board keys followed by the numpad.
pub const KEYS: &[Entry] = &[
${rows(keys)}
];
/// Edge lights of the main board followed by those of the numpad.
pub const EDGES: &[Entry] = &[
${rows(edges)}
];
`,
);
console.log(`generated ${keys.length} keys and ${edges.length} edge lights`);
