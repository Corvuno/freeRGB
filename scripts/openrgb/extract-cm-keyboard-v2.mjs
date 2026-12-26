// SPDX-License-Identifier: GPL-2.0-or-later
// Generates modules/coolermaster-keyboard-v2/src/layouts.rs by compiling OpenRGB's KeyboardLayoutManager
// and CMKeyboardDevices.cpp at the pinned commit and printing what SetupZones builds for each device
// (ANSI, ISO and JIS). Devices with SetActiveProfile in Initialize are not listed here.
// Usage: node scripts/openrgb/extract-cm-keyboard-v2.mjs <openrgb-src-dir>   (needs g++ and rustfmt)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const src = path.resolve(process.argv[2] ?? '');
if (!process.argv[2]) throw new Error('usage: extract-cm-keyboard-v2.mjs <openrgb-src-dir>');
const family = path.join(src, 'Controllers', 'CoolerMasterController', 'CMKeyboardController');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'cmkb2-'));
const write = (name, text) => fs.writeFileSync(path.join(tmp, name), text);

// The devices this module ports, with their PIDs and the upstream variable names.
const devices = [
  ['CK552 (V2 controller)', 0x007F, 'ck552_v2_device'],
  ['SK620 Black', 0x0157, 'sk620b_device'],
  ['SK620 White', 0x0159, 'sk620w_device'],
  ['SK622 Black', 0x0149, 'sk622b_device'],
  ['SK622 White', 0x014B, 'sk622w_device'],
  ['SK652', 0x015D, 'sk652_device'],
  ['SK653', 0x01AB, 'sk653_device'],
  ['MK750', 0x0067, 'mk750_device'],
];

write('RGBController.h', `#pragma once
#include <vector>
#include <string>
#include <cstdint>
enum zone_type { ZONE_TYPE_SINGLE, ZONE_TYPE_LINEAR, ZONE_TYPE_MATRIX };
struct matrix_map_type { unsigned int height; unsigned int width; std::vector<unsigned int> map; };
`);
write('LogManager.h', `#pragma once
#define LOG_TRACE(...)
#define LOG_DEBUG(...)
#define LOG_VERBOSE(...)
#define LOG_INFO(...)
#define LOG_WARNING(...)
#define LOG_ERROR(...)
`);
const externs = devices.map(([, , v]) => `extern cm_kb_device ${v};`).join('\n');
const entries = devices.map(([, , v]) => `&${v}`).join(', ');
const names = devices.map(([n]) => JSON.stringify(n)).join(', ');
const pids = devices.map(([, p]) => p).join(', ');
write('harness.cpp', `#include <cstdio>
#include "CMKeyboardDevices.h"
${externs}
int main()
{
    const cm_kb_device* devs[] = { ${entries} };
    const char* names[] = { ${names} };
    unsigned int pids[] = { ${pids} };
    KEYBOARD_LAYOUT layouts[] = { KEYBOARD_LAYOUT_ANSI_QWERTY, KEYBOARD_LAYOUT_ISO_QWERTY, KEYBOARD_LAYOUT_JIS };
    const char* lnames[] = { "ANSI", "ISO", "JIS" };
    for(int d = 0; d < ${devices.length}; d++)
    {
        for(int l = 0; l < 3; l++)
        {
            KeyboardLayoutManager kb(layouts[l], devs[d]->layout_new->base_size, devs[d]->layout_new->key_values);
            kb.ChangeKeys(*devs[d]->layout_new);
            matrix_map_type m = kb.GetKeyMap(KEYBOARD_MAP_FILL_TYPE_COUNT);
            printf("D\\t%s\\t%u\\t%s\\t%u\\t%u\\t%u\\n", names[d], pids[d], lnames[l], (unsigned)kb.GetKeyCount(), m.width, m.height);
            for(unsigned int i = 0; i < kb.GetKeyCount(); i++)
            {
                long col = -1, row = -1;
                for(unsigned int p = 0; p < m.map.size(); p++)
                {
                    if(m.map[p] == i) { col = p % m.width; row = p / m.width; break; }
                }
                printf("K\\t%u\\t%ld\\t%ld\\t%s\\n", kb.GetKeyValueAt(i), col, row, kb.GetKeyNameAt(i).c_str());
            }
        }
    }
    return 0;
}
`);
const exe = path.join(tmp, 'harness');
execFileSync('g++', ['-std=c++17', '-include', 'cstring', '-o', exe, `-I${tmp}`, `-I${family}`,
  `-I${path.join(src, 'KeyboardLayoutManager')}`, `-I${path.join(src, 'RGBController')}`,
  path.join(tmp, 'harness.cpp'), path.join(family, 'CMKeyboardDevices.cpp'),
  path.join(src, 'KeyboardLayoutManager', 'KeyboardLayoutManager.cpp'),
  path.join(src, 'RGBController', 'RGBControllerKeyNames.cpp')], { stdio: 'inherit' });
const rows = execFileSync(exe, { encoding: 'utf8' }).trim().split('\n').map((l) => l.split('\t'));
fs.rmSync(tmp, { recursive: true });

const boards = [];
for (const [tag, ...f] of rows) {
  if (tag === 'D') boards.push({ name: f[0], pid: +f[1], layout: f[2], count: +f[3], width: +f[4], height: +f[5], keys: [] });
  else boards.at(-1).keys.push({ value: +f[0], col: +f[1], row: +f[2], name: f[3] });
}
for (const b of boards) {
  if (b.keys.length !== b.count || b.count === 0) throw new Error(`${b.name} ${b.layout}: key count ${b.keys.length} vs ${b.count}`);
  if (b.keys.some((k) => k.col < 0 || k.row < 0)) throw new Error(`${b.name} ${b.layout}: key without a matrix cell`);
  if (b.keys.some((k) => k.value >= 193)) throw new Error(`${b.name} ${b.layout}: LED value outside the 193 LEDs the frame sends`);
  // Upstream data maps "Light: Left 1" and "Key: Escape" to slot 0 on all SK620 and SK622 layouts.
  // SetLeds writes colours in LED order, so the later LED wins. The module keeps the same order.
  const seen = new Map();
  for (const k of b.keys) {
    if (seen.has(k.value)) console.warn(`shared slot ${k.value} in ${b.name} ${b.layout}: ${seen.get(k.value)} and ${k.name}`);
    else seen.set(k.value, k.name);
  }
}

const out = path.join(process.cwd(), 'modules', 'coolermaster-keyboard-v2', 'src', 'layouts.rs');
fs.writeFileSync(out, [
  '// SPDX-License-Identifier: GPL-2.0-or-later',
  '// Generated by scripts/openrgb/extract-cm-keyboard-v2.mjs from OpenRGB commit',
  '// bbc77470a7cba56af60989e54ba910d5ac66a3ac; do not edit.',
  '',
  '/// LED value (linear map slot), matrix column, matrix row, key name.',
  'pub type Key = (u8, u8, u8, &\'static str);',
  '/// One keyboard model in one layout (1 ANSI, 2 ISO, 3 JIS).',
  'pub struct Board {',
  '    pub pid: u16,',
  '    pub layout: u8,',
  '    pub width: u8,',
  '    pub height: u8,',
  '    pub keys: &\'static [Key],',
  '}',
  'pub const BOARDS: &[Board] = &[',
  ...boards.map((b) => `    Board { pid: ${b.pid}, layout: ${({ ANSI: 1, ISO: 2, JIS: 3 })[b.layout]}, width: ${b.width}, height: ${b.height}, keys: &[${b.keys.map((k) => `(${k.value}, ${k.col}, ${k.row}, ${JSON.stringify(k.name)})`).join(', ')}] },`),
  '];',
  '',
].join('\n'));
execFileSync(process.platform === 'win32' ? 'rustfmt.exe' : 'rustfmt', ['--edition', '2021', out], { stdio: 'inherit' });
console.log(boards.map((b) => `${b.pid} ${b.name} ${b.layout}: ${b.count} keys ${b.width}x${b.height} max ${Math.max(...b.keys.map((k) => k.value))}`).join('\n'));
