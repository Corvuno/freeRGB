//! One LIFX light on the local network, over the LIFX LAN protocol
//! (<https://lan.developer.lifx.com/docs/packet-contents>,
//! <https://lan.developer.lifx.com/docs/changing-a-device>,
//! <https://lan.developer.lifx.com/docs/representing-color-with-hsbk>).
//!
//! Only SetColor (102) and SetLightPower (117) are sent, unicast to the
//! address the user entered. No discovery, no broadcast, no cloud.
//! Nothing is acknowledged: the messages are sent without `ack_required` and
//! without `res_required`.
use freergb_core::Rgb;

pub const PORT: u16 = 56700;
const HEADER: usize = 36;
const TYPE_SET_COLOR: u16 = 102;
const TYPE_SET_LIGHT_POWER: u16 = 117;
/// Neutral white for colours without a temperature. The docs give no default.
const KELVIN: u16 = 3500;

/// Frame header, frame address and protocol header (36 bytes) followed by the payload.
/// `target` is the bulb's serial (6 bytes), or all zeros for "any device at this address".
fn message(msg_type: u16, target: [u8; 6], payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; HEADER];
    let size = (HEADER + payload.len()) as u16;
    out[0..2].copy_from_slice(&size.to_le_bytes());
    // protocol = 1024 in the low 12 bits, addressable = 1 (bit 12), tagged = 0, origin = 0.
    out[2..4].copy_from_slice(&(1024u16 | 1 << 12).to_le_bytes());
    out[4..8].copy_from_slice(&0x4652_4742u32.to_le_bytes()); // source "FRGB"
    out[8..14].copy_from_slice(&target);
    // Bytes 14..16 are the rest of the 8-byte target field, zero.
    // Bytes 16..22 reserved, byte 22 flags: res_required and ack_required stay 0.
    out[32..34].copy_from_slice(&msg_type.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// SetColor (102): one colour for the whole light, changed over `duration_ms`.
pub fn set_color(target: [u8; 6], hsbk: [u16; 4], duration_ms: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(13);
    payload.push(0); // reserved
    for value in hsbk {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&duration_ms.to_le_bytes());
    message(TYPE_SET_COLOR, target, &payload)
}

/// SetLightPower (117): 0 turns the light off, 65535 turns it on.
pub fn set_light_power(target: [u8; 6], level: u16, duration_ms: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(6);
    payload.extend_from_slice(&level.to_le_bytes());
    payload.extend_from_slice(&duration_ms.to_le_bytes());
    message(TYPE_SET_LIGHT_POWER, target, &payload)
}

/// Converts a colour to LIFX HSBK: hue 0..=65535 for 0..360 degrees, saturation and
/// brightness 0..=65535, kelvin fixed at [`KELVIN`].
pub fn hsbk(color: Rgb) -> [u16; 4] {
    let (r, g, b) = (f32::from(color.r), f32::from(color.g), f32::from(color.b));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = (hue.rem_euclid(360.0) * 65536.0 / 360.0).round() as u32 & 0xffff;
    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    let brightness = max / 255.0;
    [
        hue as u16,
        (saturation * 65535.0).round() as u16,
        (brightness * 65535.0).round() as u16,
        KELVIN,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_color_has_the_documented_layout() {
        let serial = [0xd0, 0x73, 0xd5, 0x01, 0x02, 0x03];
        let p = set_color(serial, [0x1234, 0x5678, 0x9abc, 0xdef0], 0x0102_0304);
        assert_eq!(p.len(), 49);
        assert_eq!(p[0..2], [49, 0]); // size, little-endian
        assert_eq!(p[2..4], [0x00, 0x14]); // protocol 1024, addressable
        assert_eq!(p[4..8], *b"BGRF"); // source 0x46524742, little-endian
        assert_eq!(p[8..14], serial);
        assert_eq!(p[14..16], [0, 0]);
        assert_eq!(p[22], 0); // no acknowledgement or response requested
        assert_eq!(p[32..34], [102, 0]); // type SetColor
        assert_eq!(p[36], 0); // reserved byte of the payload
        assert_eq!(p[37..39], [0x34, 0x12]); // hue
        assert_eq!(p[39..41], [0x78, 0x56]); // saturation
        assert_eq!(p[41..43], [0xbc, 0x9a]); // brightness
        assert_eq!(p[43..45], [0xf0, 0xde]); // kelvin
        assert_eq!(p[45..49], [0x04, 0x03, 0x02, 0x01]); // duration
    }

    #[test]
    fn set_light_power_has_the_documented_layout() {
        let p = set_light_power([0; 6], 65535, 0);
        assert_eq!(p.len(), 42);
        assert_eq!(p[0..2], [42, 0]);
        assert_eq!(p[32..34], [117, 0]);
        assert_eq!(p[36..38], [0xff, 0xff]);
        assert_eq!(p[38..42], [0, 0, 0, 0]);
    }

    #[test]
    fn colours_convert_to_hsbk() {
        assert_eq!(hsbk(Rgb::BLACK), [0, 0, 0, KELVIN]);
        assert_eq!(hsbk(Rgb::new(255, 255, 255)), [0, 0, 65535, KELVIN]);
        // Red is hue 0, green 120 degrees (21845), blue 240 degrees (43690).
        assert_eq!(hsbk(Rgb::new(255, 0, 0))[..3], [0, 65535, 65535]);
        assert_eq!(hsbk(Rgb::new(0, 255, 0))[0], 21845);
        assert_eq!(hsbk(Rgb::new(0, 0, 255))[0], 43691);
        // Half brightness, grey: no saturation.
        assert_eq!(hsbk(Rgb::new(128, 128, 128))[1..3], [0, 32896]);
    }
}
