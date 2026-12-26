// SPDX-License-Identifier: GPL-2.0-or-later
// Mountain Everest. The .cpp is included to reach its static lookup tables.
#include "harness.h"
#include "RGBController_MountainKeyboard.cpp"

int main()
{
    auto* c = new RGBController_MountainKeyboard(new MountainKeyboardController(new hid_device{[](const Bytes&) {
        // Answer the wheel query at once instead of letting upstream ask 1000 times.
        Bytes reply(64, 0); reply[0] = 0x11; reply[1] = 0x14; return reply;
    }, {}}, "", ""));
    leds(*c);
    for(auto& z : zone_definitions)
        for(unsigned int n = 0; z.ptr_lut && n < z.size; n++) printf("T %d\n", (int)z.ptr_lut[n]);
    select(*c, "Direct");
    section("mode");
    c->DeviceUpdateMode();
    pattern(*c);
    section("frame");
    c->DeviceUpdateLEDs();
    c->colors[0] = 0xFFFFFF;
    section("one key changed");
    c->DeviceUpdateLEDs();
    fflush(stdout);
    _exit(0);
}
