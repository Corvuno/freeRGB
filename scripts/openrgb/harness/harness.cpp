// SPDX-License-Identifier: GPL-2.0-or-later
#include "harness.h"

bool recording = false;

static void line(char kind, const unsigned char* data, size_t size)
{
    if(!recording) return;
    printf("%c ", kind);
    for(size_t i = 0; i < size; i++) printf("%02x", data[i]);
    puts("");
}

static int reply(char kind, hid_device* dev, unsigned char* data, size_t size)
{
    Bytes answer = dev->answer ? dev->answer(dev->last) : Bytes(size, 0);
    answer.resize(std::min(size, answer.size()));
    line(kind, answer.data(), answer.size());
    memcpy(data, answer.data(), answer.size());
    return (int)answer.size();
}

int hid_write(hid_device* d, const unsigned char* b, size_t n) { line('W', b, n); d->last.assign(b, b + n); return (int)n; }
int hid_read(hid_device* d, unsigned char* b, size_t n) { return reply('R', d, b, n); }
int hid_read_timeout(hid_device* d, unsigned char* b, size_t n, int) { return reply('R', d, b, n); }
int hid_send_feature_report(hid_device* d, const unsigned char* b, size_t n) { line('F', b, n); d->last.assign(b, b + n); return (int)n; }
int hid_get_feature_report(hid_device* d, unsigned char* b, size_t n) { return reply('G', d, b, n); }
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t) { return -1; }
int hid_get_manufacturer_string(hid_device*, wchar_t* s, size_t n) { wcsncpy(s, L"Light&Salt", n); return 0; }
int hid_get_product_string(hid_device*, wchar_t* s, size_t n) { wcsncpy(s, L"Light&Salt", n); return 0; }
void hid_close(hid_device*) {}

void section(const std::string& name) { printf("S %s\n", name.c_str()); recording = true; }

void pattern(RGBController& c)
{
    for(size_t n = 0; n < c.colors.size(); n++)
        c.colors[n] = ToRGBColor(((n * 7 + 1) & 0xFF), ((n * 13 + 2) & 0xFF), ((n * 29 + 3) & 0xFF));
}

void select(RGBController& c, const std::string& mode_name)
{
    for(size_t n = 0; n < c.modes.size(); n++)
        if(c.modes[n].name == mode_name) { c.active_mode = (int)n; return; }
    throw std::runtime_error("mode " + mode_name + " not found");
}

void leds(RGBController& c)
{
    size_t first = 0;
    for(zone& z : c.zones)
    {
        printf("Z %s\t%u\n", z.name.c_str(), z.leds_count);
        for(size_t n = 0; n < z.leds_count; n++)
        {
            int x = -1, y = -1;
            for(size_t cell = 0; cell < z.matrix_map.map.size(); cell++)
                if(z.matrix_map.map[cell] == n) { x = cell % z.matrix_map.width; y = cell / z.matrix_map.width; break; }
            printf("L %d %d %u %s\n", x, y, c.leds[first + n].value, c.leds[first + n].name.c_str());
        }
        first += z.leds_count;
    }
}
