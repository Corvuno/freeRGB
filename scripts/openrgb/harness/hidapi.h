// SPDX-License-Identifier: GPL-2.0-or-later
#pragma once
#include <cstddef>
#include <cwchar>
struct hid_device;
struct hid_device_info
{
    char* path;
    unsigned short vendor_id, product_id;
    int interface_number;
    unsigned short usage_page, usage;
    hid_device_info* next;
};
int hid_write(hid_device*, const unsigned char*, size_t);
int hid_read(hid_device*, unsigned char*, size_t);
int hid_read_timeout(hid_device*, unsigned char*, size_t, int);
int hid_send_feature_report(hid_device*, const unsigned char*, size_t);
int hid_get_feature_report(hid_device*, unsigned char*, size_t);
int hid_get_serial_number_string(hid_device*, wchar_t*, size_t);
int hid_get_manufacturer_string(hid_device*, wchar_t*, size_t);
int hid_get_product_string(hid_device*, wchar_t*, size_t);
void hid_close(hid_device*);
