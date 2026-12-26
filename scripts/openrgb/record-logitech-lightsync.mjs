// SPDX-License-Identifier: GPL-2.0-or-later
// Generates modules/logitech-lightsync/tests/data/upstream.txt: every HID call
// OpenRGB's own Lightsync controllers make, compiled against a recording stub.
// Usage: node scripts/openrgb/record-logitech-lightsync.mjs <openrgb-root>  (needs g++)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(process.argv[2] ?? '../openrgb');
const family = path.join(root, 'Controllers', 'LogitechController', 'LogitechGLightsyncController');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'logitech-lightsync-'));
const write = (name, text) => fs.writeFileSync(path.join(tmp, name), text);

write('hidapi.h', `#pragma once
#include <cstddef>
struct hid_device { int port; };
void hid_close(hid_device*);
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t);
int hid_write(hid_device*, const unsigned char*, size_t);
int hid_read(hid_device*, unsigned char*, size_t);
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
enum { MODE_FLAG_HAS_SPEED = 1, MODE_FLAG_HAS_BRIGHTNESS = 16, MODE_FLAG_HAS_PER_LED_COLOR = 32 };
enum { MODE_COLORS_NONE, MODE_COLORS_PER_LED };
enum { ZONE_TYPE_SINGLE };
enum { DEVICE_TYPE_MOUSE };
struct mode { std::string name; int value = 0; unsigned int flags = 0, speed_min = 0, speed_max = 0, brightness_min = 0, brightness_max = 0, speed = 0, brightness = 0, color_mode = 0; };
struct zone { std::string name; int type = 0; unsigned int leds_min = 0, leds_max = 0, leds_count = 0; };
struct led { std::string name; };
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
#include "RGBController_LogitechGLightsync.h"
#include "RGBController_LogitechGLightsync1zone.h"
void hid_close(hid_device*) {}
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t) { return -1; }
int hid_write(hid_device* d, const unsigned char* b, size_t n) { printf("W%d ", d->port); for(size_t i = 0; i < n; i++) printf("%02x", b[i]); puts(""); return (int)n; }
int hid_read(hid_device* d, unsigned char*, size_t n) { printf("R%d %zu\\n", d->port, n); return (int)n; }
static void record(const char* title, RGBController& c)
{
    printf("D %s\\n", title);
    for(auto& l : c.leds) printf("L %s\\n", l.name.c_str());
    for(size_t i = 0; i < c.modes.size(); i++) if(c.modes[i].name == "Direct") c.active_mode = (int)i;
    c.DeviceUpdateMode();
    for(size_t i = 0; i < c.colors.size(); i++) c.colors[i] = (unsigned)(0x332211 + i * 0x444444);
    c.DeviceUpdateLEDs();
}
int main()
{
    // Arguments as in LogitechControllerDetect.cpp: usage 1, usage 2, path, index, feature, function.
    hid_device usage2{0}, usage1{1};
    { RGBController_LogitechGLightsync1zone c(new LogitechGLightsyncController(&usage1, &usage2, "", 0xFF, 0x0E, 0x3A, "")); record("C084", c); }
    { RGBController_LogitechGLightsync c(new LogitechGLightsyncController(&usage1, &usage2, "", 0xFF, 0x0E, 0x3A, "")); record("C080 C08F", c); }
    { RGBController_LogitechGLightsync1zone c(new LogitechGLightsyncController(&usage1, &usage2, "", 0xFF, 0x0E, 0x3C, "")); record("C085 C08C", c); }
}
`);
// The detector passes these arguments; stop if upstream changes them.
const detect = fs.readFileSync(path.join(root, 'Controllers', 'LogitechController', 'LogitechControllerDetect.cpp'), 'utf8');
for (const [fn, call] of [['G203', '1zone(info, name, 0xFF, 0x0E, 0x3A)'], ['G303', '2zone(info, name, 0xFF, 0x0E, 0x3A)'],
  ['G403', '2zone(info, name, 0xFF, 0x0E, 0x3A)'], ['GPRO', '1zone(info, name, 0xFF, 0x0E, 0x3C)']]) {
  const body = detect.split(`DetectLogitechMouse${fn}(hid_device_info* info, const std::string& name)\n{`)[1]?.split('\n}')[0];
  if (!body?.includes(call)) throw new Error(`detector of ${fn} changed`);
}
const exe = path.join(tmp, 'harness');
execFileSync('g++', ['-std=c++17', '-include', 'cstdint', '-include', 'mutex', '-o', exe, `-I${tmp}`, `-I${family}`,
  ...['LogitechGLightsyncController.cpp', 'RGBController_LogitechGLightsync.cpp', 'RGBController_LogitechGLightsync1zone.cpp'].map((f) => path.join(family, f)),
  path.join(tmp, 'harness.cpp')], { stdio: 'inherit' });
const text = execFileSync(exe, { encoding: 'utf8' });
fs.rmSync(tmp, { recursive: true });
fs.writeFileSync(path.join(process.cwd(), 'modules', 'logitech-lightsync', 'tests', 'data', 'upstream.txt'),
  '# Recorded from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac by scripts/openrgb/record-logitech-lightsync.mjs; do not edit.\n'
  + '# D = device PIDs, L = LED, W = write, R = read (length); 0 = usage 2, 1 = usage 1.\n' + text);
