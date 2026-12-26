// SPDX-License-Identifier: GPL-2.0-or-later
// Generates modules/msi-motherboard/tests/data/upstream.txt: the reports OpenRGB's own
// MSI motherboard controllers send, compiled against a recording HID stub.
// Usage: node scripts/openrgb/record-msi-motherboard.mjs <openrgb-root>  (needs g++)
//
// Lines: `<pid> static <hex>`  112/162-byte boards, "Static" without saving
//        `<pid> zones <hex>`   185-byte boards, zone based Direct
//        `<pid> enable <hex>`  185-byte boards, switch to per-LED Direct
//        `<pid> leds <hex>`    185-byte boards, colours of one per-LED Direct frame
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(process.argv[2] ?? '../openrgb');
const family = path.join(root, 'Controllers', 'MSIMotherboardController');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'msi-motherboard-'));
const write = (name, text) => fs.writeFileSync(path.join(tmp, name), text);

write('hidapi.h', `#pragma once
#include <cstddef>
struct hid_device { int unused; };
void hid_close(hid_device*);
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t);
int hid_write(hid_device*, const unsigned char*, size_t);
int hid_read(hid_device*, unsigned char*, size_t);
int hid_get_feature_report(hid_device*, unsigned char*, size_t);
int hid_send_feature_report(hid_device*, const unsigned char*, size_t);
`);
write('StringUtils.h', `#pragma once
#include <string>
struct StringUtils { static std::string wstring_to_string(const std::wstring) { return ""; } };
`);
write('RGBController.h', `#pragma once
#include <chrono>
#include <cstring>
#include <string>
#include <thread>
#include <vector>
typedef unsigned int RGBColor;
#define ToRGBColor(r, g, b) ((RGBColor)(((b) << 16) | ((g) << 8) | (r)))
`);
// One file per controller: each defines its own file-level zone lists.
const drive = (size) => `
#include "MSIMotherboard${size}Controller.h"
void run_${size}(unsigned short pid) {
    hid_device dev;
    MSIMotherboard${size}Controller c(&dev, "", ${size === 112 ? '' : 'pid, '}"");
    std::vector<MSI_ZONE> zones = ${size === 112
    ? '{ MSI_ZONE_J_RGB_1, MSI_ZONE_J_RAINBOW_1, MSI_ZONE_J_CORSAIR, MSI_ZONE_ON_BOARD_LED_0 }'
    : '*c.GetSupportedZones()'};
    int start = 0;
    for(MSI_ZONE zone : zones) {
        int count = zone == MSI_ZONE_ON_BOARD_LED_0 ? ${size === 112 ? 6 : '(int)c.GetMaxOnboardLeds()'} : 1;
        for(int led = count - 1; led >= 0; led--) {
            unsigned char r, g, b;
            color(start + led, r, g, b);
            MSI_ZONE value = (MSI_ZONE)(zone + led);
            c.SetMode(value, MSI_MODE_STATIC, (MSI_SPEED)0, MSI_BRIGHTNESS_LEVEL_100, false);
            c.SetZoneColor(value, r, g, b, r, g, b);
        }
        start += count;
    }
    c.Update(false);
    print(pid, "static", 0);
}`;
write('common.h', `#pragma once
#include <vector>
#include "RGBController.h"
void color(int i, unsigned char& r, unsigned char& g, unsigned char& b);
void print(unsigned short pid, const char* kind, size_t index);
size_t sent_count();
`);
write('run112.cpp', `#include "common.h"\n${drive(112)}`);
write('run162.cpp', `#include "common.h"\n${drive(162)}`);
write('run185.cpp', `#include "common.h"
#include "MSIMotherboard185Controller.h"
void run_185(unsigned short pid) {
    hid_device dev;
    MSIMotherboard185Controller c(&dev, "", pid, "");
    auto mode = c.GetSupportedDirectMode();
    if(mode == MSIMotherboard185Controller::DIRECT_MODE_DISABLED) return;
    bool per_led = mode == MSIMotherboard185Controller::DIRECT_MODE_PER_LED;
    auto size = [&](MSI_ZONE z) {
        switch(z) {
            case MSI_ZONE_J_RAINBOW_1: case MSI_ZONE_J_RAINBOW_2: return per_led ? 40 : 1;
            case MSI_ZONE_J_RAINBOW_3: case MSI_ZONE_J_CORSAIR: return per_led ? 120 : 1;
            default: return (int)c.GetMaxDirectLeds(z);
        }
    };
    // RGBController::SetupZones, then DeviceUpdateLEDs
    for(MSI_ZONE z : *c.GetSupportedZones()) c.SetZoneLEDCount(z, size(z));
    c.SetZoneLEDCount(MSI_ZONE_J_RAINBOW_1, 40);
    c.SetZoneLEDCount(MSI_ZONE_J_RAINBOW_2, 40);
    c.SetZoneLEDCount(MSI_ZONE_J_RAINBOW_3, 120);
    c.SetDirectMode(true);
    int start = 0;
    for(MSI_ZONE z : *c.GetSupportedZones()) {
        for(int led = size(z) - 1; led >= 0; led--) {
            unsigned char r, g, b;
            color(start + led, r, g, b);
            c.SetLedColor(z, led, r, g, b);
        }
        start += size(z);
    }
    size_t before = sent_count();
    c.Update(false);
    if(sent_count() == before) return; // upstream sends nothing for this board
    if(per_led) print(pid, "enable", 0);
    print(pid, per_led ? "leds" : "zones", sent_count() - 1);
}
`);
write('main.cpp', `
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include "common.h"
#include "hidapi.h"
static std::vector<std::vector<unsigned char>> sent;
void hid_close(hid_device*) {}
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t) { return -1; }
int hid_write(hid_device*, const unsigned char*, size_t n) { return (int)n; }
int hid_read(hid_device*, unsigned char* p, size_t n) { memset(p, 0, n); p[2] = 0x25; return (int)n; }
// The settings the simulated board reports; board_settings() in src/tests.rs is the same.
int hid_get_feature_report(hid_device*, unsigned char* p, size_t n) {
    for(size_t i = 1; i < n; i++) p[i] = (unsigned char)(i * 5 + 3) & 0x27;
    p[n - 1] = 0;
    return (int)n;
}
int hid_send_feature_report(hid_device*, const unsigned char* p, size_t n) { sent.emplace_back(p, p + n); return (int)n; }
size_t sent_count() { return sent.size(); }
void color(int i, unsigned char& r, unsigned char& g, unsigned char& b) {
    r = (unsigned char)(i * 7 + 1); g = (unsigned char)(i * 13 + 2); b = (unsigned char)(i * 29 + 3);
}
void print(unsigned short pid, const char* kind, size_t index) {
    printf("%04x %s ", pid, kind);
    for(unsigned char b : sent[index]) printf("%02x", b);
    printf("\\n");
}
void run_112(unsigned short); void run_162(unsigned short); void run_185(unsigned short);
int main(int argc, char** argv) {
    for(int i = 1; i + 1 < argc; i += 2) {
        sent.clear();
        unsigned short pid = (unsigned short)strtol(argv[i + 1], nullptr, 16);
        int size = atoi(argv[i]);
        size == 112 ? run_112(pid) : size == 162 ? run_162(pid) : run_185(pid);
    }
}
`);
const controller = (size) => path.join(family, `MSIMotherboard${size}Controller`, `MSIMotherboard${size}Controller.cpp`);
const pids = (size) => [...fs.readFileSync(controller(size), 'utf8').matchAll(/^\s*\{ 0x([0-9A-F]{4}),/gm)]
  .map((m) => m[1]).filter((pid) => pid !== '0076');
const exe = path.join(tmp, process.platform === 'win32' ? 'rec.exe' : 'rec');
execFileSync('g++', ['-std=c++17', '-O0', '-w', `-I${tmp}`, `-I${family}`,
  ...[112, 162, 185].map((s) => `-I${path.join(family, `MSIMotherboard${s}Controller`)}`),
  ...['main.cpp', 'run112.cpp', 'run162.cpp', 'run185.cpp'].map((f) => path.join(tmp, f)),
  ...[112, 162, 185].map(controller), '-o', exe], { stdio: 'inherit' });
// 7B16 is the board the 112-byte controller was added for (OpenRGB commit c1dc0fdf).
const args = ['112', '7B16', ...[162, 185].flatMap((s) => pids(s).flatMap((p) => [String(s), p]))];
const text = execFileSync(exe, args, { encoding: 'utf8' });
const out = path.join('modules', 'msi-motherboard', 'tests', 'data', 'upstream.txt');
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, text);
fs.rmSync(tmp, { recursive: true });
console.log(`${out}: ${text.split('\n').length - 1} reports`);
