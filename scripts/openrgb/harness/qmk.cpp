// SPDX-License-Identifier: GPL-2.0-or-later
#include "harness.h"
#include "QMKKeycodes.h"
#include "QMKKeychronController_Devices.h"
#include "RGBController_QMKKeychron.h"
#include "RGBController_QMKVialRGB.h"

// A keyboard of 3 rows and 5 columns with 14 LEDs; the last cell has none.
static const unsigned char COLS = 5, LEDS = 14;

static Bytes vial(const Bytes& last)
{
    Bytes r(last.begin() + 1, last.end());
    unsigned index = r[2] | r[3] << 8;
    if(r[0] == 0x01) { r[1] = 0; r[2] = 9; }
    if(r[0] == 0xFE) { r = Bytes(32, 0); r[0] = 6; for(int n = 4; n < 12; n++) r[n] = n; r[12] = 1; }
    if(r[0] == 0x08 && r[1] == 0x40) { r[2] = 1; r[4] = 200; }
    if(r[0] == 0x08 && r[1] == 0x41) { r[2] = 2; r[4] = 128; }
    if(r[0] == 0x08 && r[1] == 0x42)
        for(int n = 0; n < 15; n++) { unsigned e = index + n + 1; if(e > 20) e = 0xFFFF; r[2 + 2 * n] = e; r[3 + 2 * n] = e >> 8; }
    if(r[0] == 0x08 && r[1] == 0x43) { r[2] = LEDS; }
    if(r[0] == 0x08 && r[1] == 0x44) { r[2] = index * 10; r[3] = index; r[4] = 4; r[5] = index / COLS; r[6] = index % COLS; }
    if(r[0] == 0x04) { r[4] = 0; r[5] = 4 + r[2] * COLS + r[3]; }
    return r;
}

static Bytes keychron(const Bytes& last)
{
    Bytes r(last.begin() + 1, last.end());
    if(r[0] == 0x01) { r[1] = 0; r[2] = 12; }
    if(r[0] == 0xA0) r[1] = 2;
    if(r[0] == 0xA1) memcpy(&r[1], "1.2.3", 6);
    if(r[0] == 0xA2) { r[1] = 0; r[2] = 0x80; r[3] = 0; }
    if(r[0] == 0xA8 && r[1] == 0x01) { r[2] = 0; r[3] = 1; }
    if(r[0] == 0xA8 && r[1] == 0x05) { r[2] = 0; r[3] = LEDS; }
    if(r[0] == 0xA8 && r[1] == 0x06)
    {
        unsigned char row = r[2];
        r[2] = 0;
        for(int col = 0; col < 29; col++) { int led = row * COLS + col; r[3 + col] = col < COLS && led < LEDS ? led : 0xFF; }
    }
    if(r[0] == 0x04) { r[4] = 0; r[5] = 4 + r[2] * COLS + r[3]; }
    if(r[0] == 0xB2) r[1] = 0;
    return r;
}

static void frames(const std::string& name, RGBController& c)
{
    leds(c);
    recording = false;
    select(c, "Direct");
    pattern(c);
    c.colors[3] = 0;
    c.colors[4] = 0x0000FF;
    c.colors[5] = 0x00FF00;
    c.colors[6] = 0xFF0000;
    section(name + " mode");
    c.DeviceUpdateMode();
    section(name + " frame");
    c.DeviceUpdateLEDs();
}

int main()
{
    for(auto& [code, name] : qmk_keynames) printf("K %u %s\n", (unsigned)code, name.c_str());
    for(unsigned n = 0; n < KEYCHRON_PATCH_COUNT; n++)
    {
        printf("P %04x", keychron_patches[n]->pid);
        for(unsigned e = 0; e < keychron_patches[n]->num_entries; e++)
        {
            auto& p = keychron_patches[n]->patch[e];
            printf(" %u,%u,%u,%u", p.source_row, p.source_col, p.row, p.col);
        }
        puts("");
    }
    section("vial open");
    auto* v = new QMKVialRGBController(new hid_device{vial, {}}, "");
    recording = false;
    frames("vial", *new RGBController_QMKVialRGB(v));
    section("keychron open");
    auto* k = new QMKKeychronController(new hid_device{keychron, {}}, "", 0x0106);
    recording = false;
    frames("keychron", *new RGBController_QMKKeychron(k));
    fflush(stdout);
    _exit(0);
}
