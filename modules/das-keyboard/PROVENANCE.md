# Provenance
Ported from OpenRGB `bbc77470a7cba56af60989e54ba910d5ac66a3ac`, `Controllers/DasKeyboardController`.

## Current state (ported)

| Upstream path | Rust file | Adopted behaviour |
|---|---|---|
| `DasKeyboardController.cpp :: SendDataModern` | `src/report.rs::feature` | `01 payload xor` sent with `send_feature` |
| `SendInitialize` | `src/lib.rs::initialize_with_zones` | `EA 02 B0` handshake, version string, firmware `V<6..8>.<15..17>.0` |
| `ReceiveData` | `src/lib.rs::receive`, `src/report.rs::parse_reply` | 8-byte reads while the flag byte is set, XOR must be 0 |
| `SendColors` | `src/report.rs::colour` | `EA 08 78 08 key mode r g b`; key 130 (Q button) `EA 06 78 06 r g b` |
| `SendApply` | `src/report.rs::apply` | `EA 03 78 0A`, reply read and ignored |
| `DeviceUpdateZoneLEDs` | `src/lib.rs::frame` | changed keys only, then one apply per frame |
| `RGBController_DasKeyboard` modes | `MODE_DIRECT = 0x01` | Direct mode only |

Differences from upstream:
- Only the modern transfer is ported. The traditional 8-byte fallback (used when the
  modern transfer fails) is not ported, so a device that needs it is refused at
  the handshake.
- The handshake is bounded to three attempts and reads to 64 reports; upstream loops
  until the device answers.
- A 1 ms pause stands in for upstream's 0.3 ms pause between packets.
- Key positions come from the US matrix (`matrix_map_us`, 7 rows). 23 keys that the US
  matrix does not place are shown on an extra row 7. The EU layout is not used.
- A reply whose text is shorter than 17 bytes makes the device refused, as upstream
  drops the device when GetLayoutString returns NONE.
- No colour restore on exit (upstream has none).

Test status: simulated only, no hardware confirmed. The device classes are Q4 (usage page
1 / usage 0x80), Q5 and Q5S (interface 1).
