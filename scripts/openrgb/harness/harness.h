// SPDX-License-Identifier: GPL-2.0-or-later
// Recording HID stub for OpenRGB controllers, see ../record-upstream.mjs.
// Output, one record per line:
//   S name        a section starts
//   W/F hex       hid_write / hid_send_feature_report
//   R/G hex       reply given to hid_read_timeout / hid_get_feature_report
//   Z name leds   a zone of the controller
//   L x y n name  a LED: matrix position, led.value (hardware number)
//   T ...         table data, format of the family
#pragma once
#include <bits/stdc++.h>
#define private public
#define protected public
#include "RGBController.h"
#include "hidapi.h"

typedef std::vector<unsigned char> Bytes;
struct hid_device { std::function<Bytes(const Bytes&)> answer; Bytes last; };
extern bool recording;
void section(const std::string& name);
// The colours every frame uses: LED n gets (n * 7 + 1, n * 13 + 2, n * 29 + 3).
void pattern(RGBController& c);
void select(RGBController& c, const std::string& mode_name);
void leds(RGBController& c);
