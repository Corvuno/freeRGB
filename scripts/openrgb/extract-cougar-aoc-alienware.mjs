// SPDX-License-Identifier: GPL-2.0-or-later
// Generates the key tables of modules/cougar, modules/aoc-keyboard and
// modules/alienware-keyboard by compiling OpenRGB's own tables (and, for the
// AOC GK500, its KeyboardLayoutManager) and printing what SetupZones reads.
// Usage: node scripts/openrgb/extract-cougar-aoc-alienware.mjs <openrgb-root>  (needs g++)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(process.argv[2] ?? '../openrgb');
const read = (p) => fs.readFileSync(path.join(root, 'Controllers', p), 'utf8');
// The initialiser of `name`, from its opening brace to the matching one.
function block(source, name) {
  const at = source.search(new RegExp(`\\b${name}\\b(\\[[^\\]]*\\])*\\s*=?\\s*\\{`));
  if (at < 0) throw new Error(`${name} not found`);
  let i = source.indexOf('{', at);
  const start = i;
  for (let depth = 0; i < source.length; i++) {
    if (source[i] === '{') depth++;
    if (source[i] === '}' && --depth === 0) return source.slice(start, i + 1);
  }
  throw new Error(`${name} not closed`);
}

const cougar = read('CougarController/CougarKeyboardController/RGBController_CougarKeyboard.cpp');
const cougarController = read('CougarController/CougarKeyboardController/CougarKeyboardController.cpp');
const aoc = read('AOCKeyboardController/RGBController_AOCKeyboard.cpp');
const aw = ['410', '510'].map((n) => {
  const dir = `AlienwareKeyboardController/AlienwareAW${n}KController/`;
  return { n, rgb: read(`${dir}RGBController_AlienwareAW${n}K.cpp`), h: read(`${dir}AlienwareAW${n}KController.h`) };
});

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'keyboards-'));
fs.writeFileSync(path.join(tmp, 'harness.cpp'), `#include <cstdio>
#include <string>
#include "KeyboardLayoutManager.h"
#include "RGBControllerKeyNames.h"
#include "LogManager.h"
// Logging is not under test.
LogManager* LogManager::get() { return nullptr; }
void LogManager::LogEntry(const char*, int, unsigned int, const char*, ...) {}
#define NA 0xFFFFFFFF
static void key(unsigned code, const char* name) { printf("K\\t%u\\t%s\\n", code, name); }
static void cell(unsigned led, int x, int y) { if(led != NA) printf("C\\t%u\\t%d\\t%d\\n", led, x, y); }
namespace cougar {
static unsigned int matrix_map[6][23] = ${block(cougar, 'matrix_map')};
static const char* led_names[] = ${block(cougar, 'led_names')};
static unsigned char codes[] = ${block(cougarController, 'keyvalue_map')};
static void dump()
{
    printf("T\\tCOUGAR\\t23\\t6\\n");
    for(unsigned i = 0; i < sizeof(codes); i++) key(codes[i], led_names[i]);
    for(int y = 0; y < 6; y++) for(int x = 0; x < 23; x++) cell(matrix_map[y][x], x, y);
}
}
${aw.map(({ n, rgb, h }) => `namespace aw${n} {
${[...h.matchAll(new RegExp(`ALIENWARE_AW${n}K_ZONE_DIRECT_\\w+\\s*=\\s*0x[0-9A-Fa-f]+`, 'g'))].map((m) => `static const int ${m[0]};`).join('\n')}
static unsigned int matrix_map[][24] = ${block(rgb, 'matrix_map')};
struct led_type { const char* name; const unsigned char zone; const unsigned char idx; };
static const led_type led_names[] = ${block(rgb, 'led_names')};
static void dump()
{
    printf("T\\tAW${n}K\\t24\\t%u\\n", (unsigned)(sizeof(matrix_map) / sizeof(matrix_map[0])));
    for(const led_type& l : led_names) key(l.idx, l.name);
    for(int y = 0; y < (int)(sizeof(matrix_map) / sizeof(matrix_map[0])); y++) for(int x = 0; x < 24; x++) cell(matrix_map[y][x], x, y);
}
}`).join('\n')}
static void dump_aoc()
{
    layout_values values = ${block(aoc, 'aoc_keyboard_offset_values')};
    KeyboardLayoutManager kb(KEYBOARD_LAYOUT_ANSI_QWERTY, KEYBOARD_SIZE_FULL, values);
    auto map = kb.GetKeyMap(KEYBOARD_MAP_FILL_TYPE_COUNT);
    printf("T\\tGK500\\t%u\\t%u\\n", (unsigned)map.width, (unsigned)map.height);
    for(unsigned i = 0; i < kb.GetKeyCount(); i++) key(kb.GetKeyValueAt(i), kb.GetKeyNameAt(i).c_str());
    for(unsigned y = 0; y < map.height; y++) for(unsigned x = 0; x < map.width; x++) cell(map.map[y * map.width + x], x, y);
}
int main()
{
    cougar::dump();
    aw410::dump();
    aw510::dump();
    dump_aoc();
}
`);
const exe = path.join(tmp, 'harness');
execFileSync('g++', ['-std=c++17', '-include', 'cstring', '-o', exe,
  ...['KeyboardLayoutManager', 'RGBController', 'dependencies/json', ''].map((d) => `-I${path.join(root, d)}`),
  path.join(tmp, 'harness.cpp'),
  path.join(root, 'KeyboardLayoutManager', 'KeyboardLayoutManager.cpp'),
  path.join(root, 'RGBController', 'RGBControllerKeyNames.cpp')], { stdio: 'inherit' });
const rows = execFileSync(exe, { encoding: 'utf8' }).trim().split('\n').map((l) => l.split('\t'));
fs.rmSync(tmp, { recursive: true });

const tables = [];
for (const [tag, ...f] of rows) {
  if (tag === 'T') tables.push({ name: f[0], width: +f[1], height: +f[2], keys: [], cells: new Map() });
  else if (tag === 'K') tables.at(-1).keys.push({ code: +f[0], name: f[1].replace(/^Key: /, 'Key: ') });
  else tables.at(-1).cells.set(+f[0], [+f[1], +f[2]]);
}
for (const t of tables) {
  // LEDs outside upstream's matrix get a row below it.
  let spare = 0;
  t.keys.forEach((k) => (k.spare = false));
  t.keys.forEach((k, i) => {
    [k.col, k.row] = t.cells.get(i) ?? [spare % t.width, t.height + Math.floor(spare++ / t.width)];
  });
  if (spare) console.warn(`${t.name}: ${spare} LEDs outside the matrix`);
  t.height += Math.ceil(spare / t.width);
}
const emit = (module, names) => {
  const out = path.join(process.cwd(), 'modules', module, 'src', 'keys.rs');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, [
    '// SPDX-License-Identifier: GPL-2.0-or-later',
    '// Generated by scripts/openrgb/extract-cougar-aoc-alienware.mjs from OpenRGB',
    '// bbc77470a7cba56af60989e54ba910d5ac66a3ac; do not edit.',
    '',
    '/// Key code on the wire, column, row, name.',
    'pub type Key = (u8, u8, u8, &\'static str);',
    ...tables.filter((t) => names.includes(t.name)).flatMap((t) => [
      `pub const ${t.name}_WIDTH: u16 = ${t.width};`,
      `pub const ${t.name}_HEIGHT: u16 = ${t.height};`,
      `pub const ${t.name}: &[Key] = &[${t.keys.map((k) => `(${k.code}, ${k.col}, ${k.row}, ${JSON.stringify(k.name)})`).join(', ')}];`,
    ]),
    '',
  ].join('\n'));
  execFileSync(process.platform === 'win32' ? 'rustfmt.exe' : 'rustfmt', ['--edition', '2021', out], { stdio: 'inherit' });
};
emit('cougar', ['COUGAR']);
emit('alienware-keyboard', ['AW410K', 'AW510K']);
emit('aoc-keyboard', ['GK500']);
console.log(tables.map((t) => `${t.name}=${t.keys.length} ${t.width}x${t.height}`).join(' '));
