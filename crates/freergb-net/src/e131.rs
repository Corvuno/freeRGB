//! E1.31 (streaming ACN), ANSI E1.31 data packets sent by unicast.

pub const PORT: u16 = 5568;
pub const MAX_UNIVERSE: u16 = 63_999;
const DEFAULT_PRIORITY: u8 = 100;
const STREAM_TERMINATED: u8 = 0x40;
/// Octets before the first channel: three layers and the DMX start code.
const HEADER: usize = 126;

/// Whole pixels per universe (512 channels).
pub fn pixels_per_universe(rgbw: bool) -> usize {
    if rgbw {
        128
    } else {
        170
    }
}

pub fn universes(leds: usize, rgbw: bool) -> usize {
    leds.div_ceil(pixels_per_universe(rgbw))
}

/// One data packet with at most 512 channels and start code 0.
pub fn packet(
    cid: &[u8; 16],
    source: &str,
    universe: u16,
    sequence: u8,
    terminated: bool,
    channels: &[u8],
) -> Vec<u8> {
    let channels = &channels[..channels.len().min(512)];
    let total = HEADER + channels.len();
    // Each layer starts with 0x7 and the number of octets from here to the end.
    let length = |from: usize| (0x7000 | (total - from) as u16).to_be_bytes();
    let mut p = Vec::with_capacity(total);
    // Root layer.
    p.extend(0x0010_u16.to_be_bytes()); // preamble size
    p.extend(0_u16.to_be_bytes()); // post-amble size
    p.extend(b"ASC-E1.17\0\0\0");
    p.extend(length(16));
    p.extend(0x0000_0004_u32.to_be_bytes()); // VECTOR_ROOT_E131_DATA
    p.extend(cid);
    // Framing layer.
    p.extend(length(38));
    p.extend(0x0000_0002_u32.to_be_bytes()); // VECTOR_E131_DATA_PACKET
    let mut name = [0; 64];
    let used = source.len().min(63);
    name[..used].copy_from_slice(&source.as_bytes()[..used]);
    p.extend(name);
    p.push(DEFAULT_PRIORITY);
    p.extend(0_u16.to_be_bytes()); // no synchronisation universe
    p.push(sequence);
    p.push(if terminated { STREAM_TERMINATED } else { 0 });
    p.extend(universe.to_be_bytes());
    // DMP layer.
    p.extend(length(115));
    p.push(0x02); // VECTOR_DMP_SET_PROPERTY
    p.push(0xa1); // address and data type
    p.extend(0_u16.to_be_bytes()); // first property address
    p.extend(1_u16.to_be_bytes()); // address increment
    p.extend((channels.len() as u16 + 1).to_be_bytes());
    p.push(0); // DMX start code
    p.extend(channels);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_universe_byte_for_byte() {
        let cid = [0xab; 16];
        let p = packet(&cid, "freeRGB", 0x0102, 7, false, &[5; 512]);
        let mut expected = vec![
            0x00, 0x10, 0x00, 0x00, b'A', b'S', b'C', b'-', b'E', b'1', b'.', b'1', b'7', 0, 0, 0,
            0x72, 0x6e, 0, 0, 0, 4,
        ];
        expected.extend(cid);
        expected.extend([0x72, 0x58, 0, 0, 0, 2]);
        expected.extend(b"freeRGB");
        expected.extend([0; 57]);
        expected.extend([100, 0, 0, 7, 0, 0x01, 0x02]);
        expected.extend([0x72, 0x0b, 0x02, 0xa1, 0, 0, 0, 1, 0x02, 0x01, 0]);
        expected.extend([5; 512]);
        assert_eq!(expected.len(), 638);
        assert_eq!(p, expected);
    }

    #[test]
    fn short_universe_lengths_and_termination() {
        let p = packet(&[0; 16], &"x".repeat(80), 1, 0, true, &[1, 2, 3]);
        assert_eq!(p.len(), 129);
        assert_eq!(p[16..18], [0x70, 113]);
        assert_eq!(p[38..40], [0x70, 91]);
        assert_eq!(p[107], 0, "source name stays null-terminated");
        assert_eq!(p[112], 0x40);
        assert_eq!(p[115..117], [0x70, 14]);
        assert_eq!(p[123..], [0, 4, 0, 1, 2, 3]);
    }

    #[test]
    fn pixels_never_span_universes() {
        assert_eq!(universes(170, false), 1);
        assert_eq!(universes(171, false), 2);
        assert_eq!(universes(129, true), 2);
    }
}
