// SPDX-License-Identifier: GPL-2.0-or-later
#include "harness.h"
#include "RazerController.h"
#include "RGBController_Razer.h"
#include "RazerHanboController.h"
#include "RGBController_RazerHanbo.h"

int main()
{
    for(unsigned short pid : { 0x0043, 0x003E, 0x0024, 0x0025, 0x0208, 0x0207, 0x0287, 0x028D })
    {
        recording = false;
        auto* dev = new hid_device;
        auto* c = new RGBController_Razer(new RazerController(dev, dev, "", pid, ""));
        select(*c, "Direct");
        // Upstream reads past the end when a device has fewer LEDs than its
        // matrix has cells; make those cells dark.
        size_t count = c->colors.size();
        pattern(*c);
        c->colors.resize(8 * 23, 0);
        char name[16];
        snprintf(name, sizeof(name), "%04x", pid);
        section(std::string(name) + " mode");
        c->DeviceUpdateMode();
        section(std::string(name) + " frame");
        c->DeviceUpdateLEDs();
        printf("T %zu\n", count);
    }
    auto* dev = new hid_device;
    dev->answer = [](const Bytes& last) {
        Bytes reply(65, 0);
        if(last[1] == 0x01) { reply[0] = 0x02; reply[29] = 1; reply[30] = 0x23; }
        return reply;
    };
    section("0f35 mode");
    auto* controller = new RazerHanboController(dev, "", 0x0F35, "");
    recording = false;
    auto* c = new RGBController_RazerHanbo(controller);
    pattern(*c);
    section("0f35 frame");
    c->DeviceUpdateLEDs();
    printf("T %s\n", controller->GetFirmwareString().c_str());
    fflush(stdout);
    _exit(0);
}
