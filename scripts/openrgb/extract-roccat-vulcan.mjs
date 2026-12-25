// SPDX-License-Identifier: GPL-2.0-or-later
// Generates modules/roccat-vulcan/src/layouts_table.rs and tests/data/upstream.txt by
// compiling OpenRGB's own Vulcan controller against a recording HID stub: the
// tables are what SetupZones sees, the recording is every HID call it makes.
// Usage: node scripts/openrgb/extract-roccat-vulcan.mjs <openrgb-root>  (needs g++)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(process.argv[2] ?? '../openrgb');
const family = path.join(root, 'Controllers', 'RoccatController', 'RoccatVulcanKeyboardController');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'roccat-vulcan-'));
const write = (name, text) => fs.writeFileSync(path.join(tmp, name), text);

write('hidapi.h', `#pragma once
#include <cstddef>
struct hid_device { int port; };
void hid_close(hid_device*);
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t);
int hid_get_feature_report(hid_device*, unsigned char*, size_t);
int hid_send_feature_report(hid_device*, const unsigned char*, size_t);
int hid_write(hid_device*, const unsigned char*, size_t);
int hid_read_timeout(hid_device*, unsigned char*, size_t, int);
`);
write('LogManager.h', `#pragma once
#define LOG_DEBUG(...)
#define LOG_INFO(...)
#define LOG_WARNING(...)
#define LOG_ERROR(...)
`);
write('StringUtils.h', `#pragma once
#include <string>
struct StringUtils { static std::string wstring_to_string(const std::wstring) { return ""; } };
`);
write('RGBController.h', `#pragma once
#include <string>
#include <vector>
typedef unsigned int RGBColor;
#define RGBGetRValue(rgb) (rgb & 0x000000FF)
#define RGBGetGValue(rgb) ((rgb >> 8) & 0x000000FF)
#define RGBGetBValue(rgb) ((rgb >> 16) & 0x000000FF)
enum { MODE_FLAG_HAS_SPEED = 1, MODE_FLAG_HAS_BRIGHTNESS = 16, MODE_FLAG_HAS_PER_LED_COLOR = 32, MODE_FLAG_AUTOMATIC_SAVE = 512 };
enum { MODE_COLORS_NONE, MODE_COLORS_PER_LED };
enum { ZONE_TYPE_SINGLE, ZONE_TYPE_LINEAR, ZONE_TYPE_MATRIX };
enum { DEVICE_TYPE_KEYBOARD };
struct mode { std::string name; int value = 0; unsigned int flags = 0, speed_min = 0, speed_max = 0, brightness_min = 0, brightness_max = 0, speed = 0, brightness = 0, color_mode = 0; };
struct matrix_map_type { unsigned int height = 0, width = 0; unsigned int* map = nullptr; void Set(unsigned int h, unsigned int w, unsigned int* m) { height = h; width = w; map = m; } };
struct zone { std::string name; int type = 0; unsigned int leds_min = 0, leds_max = 0, leds_count = 0; matrix_map_type matrix_map; };
struct led { std::string name; unsigned int value = 0; };
struct RGBController
{
    std::string name, vendor, description, version, serial, location;
    int type = 0, active_mode = 0;
    std::vector<led> leds; std::vector<zone> zones; std::vector<mode> modes; std::vector<RGBColor> colors;
    virtual ~RGBController() {}
    void SetupColors() { colors.assign(leds.size(), 0); }
    void Shutdown() {}
    virtual void SetupZones() = 0;
    virtual void DeviceUpdateLEDs() = 0;
    virtual void DeviceUpdateZoneLEDs(int) = 0;
    virtual void DeviceUpdateSingleLED(int) = 0;
    virtual void DeviceUpdateMode() = 0;
};
`);
write('harness.cpp', `#include <cstdio>
#include <cstdlib>
#include <cstring>
#include "RGBController_RoccatVulcanKeyboard.h"
static unsigned char version, layout;
static void dump(const char* tag, const unsigned char* d, size_t n) { printf("%s ", tag); for(size_t i = 0; i < n; i++) printf("%02x", d[i]); puts(""); }
void hid_close(hid_device*) {}
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t) { return -1; }
int hid_get_feature_report(hid_device* d, unsigned char* b, size_t n)
{
    printf("G%d %02x %zu\\n", d->port, b[0], n);
    if(b[0] == 0x04) b[1] = 1; else { b[2] = version; b[6] = layout; }
    return (int)n;
}
int hid_send_feature_report(hid_device* d, const unsigned char* b, size_t n) { dump(d->port ? "F1" : "F0", b, n); return (int)n; }
int hid_write(hid_device* d, const unsigned char* b, size_t n) { dump(d->port ? "W1" : "W0", b, n); return (int)n; }
int hid_read_timeout(hid_device* d, unsigned char*, size_t n, int ms) { printf("R%d %zu %d\\n", d->port, n, ms); return 0; }
int main(int, char** a)
{
    uint16_t pid = (uint16_t)strtoul(a[1], nullptr, 16); version = atoi(a[2]); layout = atoi(a[3]);
    hid_device ctrl{0}, led{1};
    RGBController_RoccatVulcanKeyboard k(new RoccatVulcanKeyboardController(&ctrl, &led, (char*)"", pid, ""));
    if(k.leds.empty()) return 3;
    // Slots upstream names "" (KEY_EN_UNUSED) have no key; the module leaves them black.
    unsigned int i = 0;
    for(size_t j = 0; j < k.colors.size(); j++, i++)
        if(k.leds[j].name.empty()) i--; else k.colors[j] = ((i * 7 + 1) & 255) | (((i * 13 + 2) & 255) << 8) | (((i * 29 + 3) & 255) << 16);
    k.DeviceUpdateLEDs();
    unsigned int n = 0;
    for(auto& z : k.zones)
    {
        printf("Z\\t%s\\t%u\\t%u\\t%u\\n", z.name.c_str(), z.leds_count, z.matrix_map.width, z.matrix_map.height);
        for(unsigned int i = 0; i < z.matrix_map.width * z.matrix_map.height; i++)
            if(z.matrix_map.map[i] != 0xFFFFFFFF) printf("M\\t%u\\t%u\\t%u\\n", z.matrix_map.map[i], i % z.matrix_map.width, i / z.matrix_map.width);
        for(unsigned int i = 0; i < z.leds_count; i++, n++) printf("L\\t%u\\t%s\\n", k.leds[n].value, k.leds[n].name.c_str());
    }
}
`);
const exe = path.join(tmp, 'harness');
execFileSync('g++', ['-std=c++17', '-include', 'cstdint', '-o', exe, `-I${tmp}`, `-I${family}`, `-I${path.join(root, 'RGBController')}`,
  path.join(tmp, 'harness.cpp'), path.join(family, 'RoccatVulcanKeyboardController.cpp'),
  path.join(family, 'RGBController_RoccatVulcanKeyboard.cpp'),
  path.join(root, 'RGBController', 'RGBControllerKeyNames.cpp')], { stdio: 'inherit' });

const run = (pid, version, layout) => {
  try {
    return execFileSync(exe, [pid, `${version}`, `${layout}`], { encoding: 'utf8' }).trim().split('\n');
  } catch (e) {
    if (e.status === 3) return null; // upstream has no key table for this layout
    throw e;
  }
};

const PIDS = ['307A', '3098', '2FEE', '30F7', '311A', '2F4E', '2F09', '2EE2', '314C', '3124', '69A0', '501B', '5023', '5001'];
const tables = [];
const devices = [];
const golden = ['# Recorded from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac by scripts/openrgb/extract-roccat-vulcan.mjs; do not edit.',
  '# G = get feature (id, length), F = send feature, W = write, R = read (length, timeout); 0 = control, 1 = LED interface.'];
for (const pid of PIDS) {
  const known = [];
  for (const layout of [0, 2, 6]) {
    const lines = run(pid, 103, layout);
    if (!lines) continue;
    const zones = [];
    for (const [tag, ...f] of lines.filter((l) => /^[ZML]\t/.test(l)).map((l) => l.split('\t'))) {
      if (tag === 'Z') zones.push({ name: f[0], width: +f[2], height: +f[3], at: new Map(), leds: [] });
      else if (tag === 'M') {
        if (zones.at(-1).at.has(+f[0])) throw new Error(`${pid}/${layout}: LED ${f[0]} has two cells`);
        zones.at(-1).at.set(+f[0], [+f[1], +f[2]]);
      } else zones.at(-1).leds.push({ id: +f[0], name: f[1] });
    }
    const [keys, ...rest] = zones;
    let { width, height } = keys;
    const leds = keys.leds.flatMap((l, i) => {
      if (!l.name) { keys.at.delete(i); return []; }
      if (!keys.at.has(i)) throw new Error(`${pid}/${layout}: LED ${i} (${l.name}) has no cell`);
      return [[l.id, ...keys.at.get(i), l.name]];
    });
    if (keys.at.size !== leds.length) throw new Error(`${pid}/${layout}: a cell without an LED`);
    // Upstream gives linear zones no place: rows below the keys, in zone order.
    let x = 0;
    if (rest.length) height += 1;
    for (const z of rest) {
      if (x + z.leds.length > width) { x = 0; height += 1; }
      for (const l of z.leds) leds.push([l.id, x++, height - 1, l.name]);
    }
    if (new Set(leds.map((l) => l[0])).size !== leds.length) throw new Error(`${pid}/${layout}: two LEDs share an id`);
    const text = JSON.stringify([width, height, leds]);
    let index = tables.findIndex((t) => t.text === text);
    if (index < 0) index = tables.push({ text, width, height, leds }) - 1;
    known.push([layout, index]);
    // Version 1.16 switches the length field to big endian; once per device is enough.
    for (const version of layout === (known[0][0]) ? [103, 116] : [103]) {
      golden.push(`D ${pid} ${version} ${layout}`, ...run(pid, version, layout).filter((l) => /^[GFWR]\d /.test(l)));
    }
  }
  devices.push([pid, known]);
}
fs.rmSync(tmp, { recursive: true });

const mod = path.join(process.cwd(), 'modules', 'roccat-vulcan');
const out = path.join(mod, 'src', 'layouts_table.rs');
fs.writeFileSync(out, [
  '// SPDX-License-Identifier: GPL-2.0-or-later',
  '// Generated by scripts/openrgb/extract-roccat-vulcan.mjs from OpenRGB',
  '// bbc77470a7cba56af60989e54ba910d5ac66a3ac; do not edit.',
  '',
  '/// Hardware LED id, column, row, name.',
  "pub type Key = (u8, u8, u8, &'static str);",
  '#[derive(Debug, PartialEq)]',
  'pub struct Layout {',
  '    pub width: u16,',
  '    pub height: u16,',
  "    pub keys: &'static [Key],",
  '}',
  '/// PID, then upstream layout number (0 US, 2 ISO, 6 JIS) and index into `LAYOUTS`.',
  "pub const DEVICES: &[(u16, &[(u8, usize)])] = &[",
  ...devices.map(([pid, known]) => `    (0x${pid}, &[${known.map(([l, i]) => `(${l}, ${i})`).join(', ')}]),`),
  '];',
  'pub const LAYOUTS: &[Layout] = &[',
  ...tables.map((t) => `    Layout { width: ${t.width}, height: ${t.height}, keys: &[${t.leds.map((l) => `(${l[0]}, ${l[1]}, ${l[2]}, ${JSON.stringify(l[3])})`).join(', ')}] },`),
  '];',
  '',
].join('\n'));
execFileSync(process.platform === 'win32' ? 'rustfmt.exe' : 'rustfmt', ['--edition', '2021', out], { stdio: 'inherit' });
fs.mkdirSync(path.join(mod, 'tests', 'data'), { recursive: true });
fs.writeFileSync(path.join(mod, 'tests', 'data', 'upstream.txt'), golden.join('\n') + '\n');
console.log(devices.map(([pid, known]) => `${pid}: ${known.map(([l, i]) => `${l}=#${i} (${tables[i].leds.length})`).join(', ')}`).join('\n'));
