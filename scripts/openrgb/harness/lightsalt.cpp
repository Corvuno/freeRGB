// SPDX-License-Identifier: GPL-2.0-or-later
#include "harness.h"
#include "RGBController_LightSaltKeyboard.h"
#include "RGBController_LightSaltKeypad.h"

static void record(const char* name, RGBController_LightSalt* c)
{
    leds(*c);
    for(int n = 0; n < c->table.led.count; n++) printf("T %d %d\n", c->table.led.indices[n], c->table.led.deflections[n]);
    recording = false;
    select(*c, "Custom");
    c->modes[c->active_mode].brightness = c->modes[c->active_mode].brightness_max;
    c->modes[c->active_mode].speed = 0;
    RGBColor filter = c->colors.back();
    pattern(*c);
    c->colors.back() = filter;
    section(std::string(name) + " mode");
    c->DeviceUpdateMode();
    section(std::string(name) + " frame");
    c->DeviceUpdateLEDs();
}

int main()
{
    for(std::string kind : { "Light&Salt_keyboard1", "Light&Salt_KEY_PAD" })
    {
        hid_device_info info = {};
        info.path = (char*)"";
        auto* dev = new hid_device;
        dev->answer = [kind](const Bytes& last) {
            Bytes reply(32, 0);
            std::string text = last[2] == 0xF5 ? std::string("\xFE\xF5\x06") + "LS" : kind + '\0' + "V1.2";
            memcpy(reply.data(), text.data(), text.size());
            return reply;
        };
        printf("K %s\n", kind.c_str());
        section(kind + " open");
        auto* controller = new LightSaltController(dev, info);
        if(controller->GetDeviceType() == LIGHTSALT_TYPE_KEYBOARD) record(kind.c_str(), new RGBController_LightSaltKeyboard(controller));
        else record(kind.c_str(), new RGBController_LightSaltKeypad(controller));
    }
    fflush(stdout);
    _exit(0);
}
