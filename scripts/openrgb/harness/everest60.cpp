// SPDX-License-Identifier: GPL-2.0-only
// Mountain Everest 60; the upstream files are GPL-2.0-only.
#include "harness.h"
#include "RGBController_Mountain60Keyboard.h"

int main()
{
    section("open");
    auto* controller = new Mountain60KeyboardController(new hid_device, "", "");
    auto* c = new RGBController_Mountain60Keyboard(controller);
    leds(*c);
    select(*c, "Direct");
    section("select");
    controller->SelectMode(c->modes[c->active_mode].value);
    pattern(*c);
    section("frame");
    c->DeviceUpdateLEDs();
    section("tick");
    controller->UpdateData();
    fflush(stdout);
    _exit(0);
}
