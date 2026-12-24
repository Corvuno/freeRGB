// SPDX-License-Identifier: GPL-2.0-or-later
// Generates modules/logitech-hidpp-mouse/tests/data/upstream.txt: every HID call
// OpenRGB's own Lightspeed code makes, compiled against a simulated mouse.
// Usage: node scripts/openrgb/record-logitech-hidpp-mouse.mjs <openrgb-root>  (needs g++)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(process.argv[2] ?? '../openrgb');
const family = path.join(root, 'Controllers', 'LogitechController');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'logitech-hidpp-'));
const write = (name, text) => fs.writeFileSync(path.join(tmp, name), text);

write('hidapi.h', `#pragma once
#include <cstddef>
struct hid_device { int port; };
void hid_close(hid_device*);
int hid_write(hid_device*, const unsigned char*, size_t);
int hid_read(hid_device*, unsigned char*, size_t);
int hid_read_timeout(hid_device*, unsigned char*, size_t, int);
`);
write('LogManager.h', `#pragma once
#include <string>
enum { LL_DEBUG = 5 };
struct LogManager { static LogManager* get() { static LogManager m; return &m; } int GetLogLevel() { return 0; } };
#define LOG_DEBUG(...) do {} while(0)
#define LOG_INFO(...) do {} while(0)
#define LOG_WARNING(...) do {} while(0)
#define LOG_ERROR(...) do {} while(0)
`);
// The simulated mouse of tests/upstream.rs: feature 0x8070 at index 7, two
// zones (Primary, Logo), effects "off", "fixed", "cycle"; name feature at 3.
write('harness.cpp', `#include <cstdio>
#include <cstring>
#include <deque>
#include <string>
#include "LogitechProtocolCommon.h"
static std::deque<std::string> queues[2];
void hid_close(hid_device*) {}
static bool receiver = false;
int hid_write(hid_device* d, const unsigned char* b, size_t n)
{
    std::deque<std::string>& queue = queues[d->port];
    if(receiver) printf("W%d ", d->port); else printf("W "); for(size_t i = 0; i < n; i++) printf("%02x", b[i]); puts("");
    if(b[0] == 0x10)
    {
        // The receiver: notifications off, one paired G502 (407F) in slot 1.
        std::string s((const char*)b, 4);
        s.resize(7, '\\0');
        if(b[2] == 0x81 && b[3] == 0x02) s[5] = 1;
        queue.push_back(s);
        if(b[2] == 0x80 && b[3] == 0x02) queue.push_back(std::string("\\x10\\x01\\x41\\x04\\x02\\x7f\\x40", 7));
        return (int)n;
    }
    std::string r((const char*)b, 4);
    r.resize(20, '\\0');
    if(b[2] == 0) { r[4] = (b[4] == 0x80) ? 7 : 3; }
    else if(b[2] == 3) { if(b[3] == 0x01) r[4] = 5; else if(b[3] == 0x11) memcpy(&r[4], "Mouse", 5); else r[4] = 3; }
    else if(b[3] == 0x00) { r[4] = 2; }
    else if(b[3] == 0x10) { r[4] = b[4]; r[6] = b[4] + 1; r[7] = 3; }
    else if(b[3] == 0x20) { const int ids[] = {0, 1, 3}; r[4] = b[4]; r[5] = b[5]; r[7] = ids[b[5]]; }
    queue.push_back(r);
    return (int)n;
}
int hid_read_timeout(hid_device* d, unsigned char* b, size_t n, int)
{
    std::deque<std::string>& queue = queues[d->port];
    if(queue.empty()) return 0;
    std::string r = queue.front(); queue.pop_front();
    memcpy(b, r.data(), r.size() < n ? r.size() : n);
    return (int)r.size();
}
int hid_read(hid_device* d, unsigned char* b, size_t n) { return hid_read_timeout(d, b, n, 0); }
int main(int argc, char**)
{
    if(argc > 1)
    {
        // As DetectLogitechLightspeedReceiver: usage 1 and usage 2 of the receiver.
        receiver = true;
        hid_device shortd{0}, longd{1};
        usages both = {{1, &shortd}, {2, &longd}};
        wireless_map found;
        getWirelessDevice(both, 0xC539, &found);
        char path[] = "";
        logitech_device mouse(path, both, found.begin()->second, true);
        mouse.setDirectMode(true);
        mouse.setMode(1, 0, 0, 0x11, 0x22, 0x33, 0);
        mouse.setMode(1, 0, 1, 0x44, 0x55, 0x66, 0);
        return 0;
    }
    hid_device dev{0};
    char path[] = "";
    // As DetectLogitechWired: one handle, usage 2, device index 0xFF.
    logitech_device mouse(path, {{2, &dev}}, LOGITECH_DEFAULT_DEVICE_INDEX, false);
    mouse.setDirectMode(true);
    // As RGBController_LogitechLightspeed: "Direct" is the fixed effect of LED 0.
    mouse.setMode(1, 0, 0, 0x11, 0x22, 0x33, 0);
    mouse.setMode(1, 0, 1, 0x44, 0x55, 0x66, 0);
}
`);
const exe = path.join(tmp, 'harness');
execFileSync('g++', ['-std=c++17', '-DWIN32', '-include', 'cstdint', '-include', 'mutex', '-include', 'memory', '-include', 'thread', '-o', exe,
  `-I${tmp}`, `-I${family}`, path.join(family, 'LogitechProtocolCommon.cpp'), path.join(tmp, 'harness.cpp')], { stdio: 'inherit' });
const text = execFileSync(exe, { encoding: 'utf8' });
// Upstream never sets the register address of its first read and write, so it
// is whatever lay on the stack. Record 00, the register the code means.
const receiver = execFileSync(exe, ['receiver'], { encoding: 'utf8' })
  .replace(/^W0 10ff81../m, 'W0 10ff8100')
  .replace(/^W0 10ff80../m, 'W0 10ff8000');
fs.rmSync(tmp, { recursive: true });
fs.writeFileSync(path.join(process.cwd(), 'modules', 'logitech-hidpp-mouse', 'tests', 'data', 'upstream.txt'),
  '# Recorded from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac by scripts/openrgb/record-logitech-hidpp-mouse.mjs; do not edit.\n'
  + text);
fs.writeFileSync(path.join(process.cwd(), 'modules', 'logitech-lightspeed-receiver', 'tests', 'data', 'upstream.txt'),
  '# Recorded from OpenRGB bbc77470a7cba56af60989e54ba910d5ac66a3ac by scripts/openrgb/record-logitech-hidpp-mouse.mjs; do not edit.\n'
  + '# W0 = short reports (usage 1), W1 = long reports (usage 2).\n'
  + receiver);
