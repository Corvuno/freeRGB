//! DDP, the Distributed Display Protocol (<http://www.3waylabs.com/ddp/>).
//!
//! Ten header bytes: flags, sequence, data type, destination id, data offset
//! (32 bit, in bytes) and data length (16 bit), both big-endian.

pub const PORT: u16 = 4048;
/// Data bytes per packet: 480 RGB or 360 RGBW pixels, fits one Ethernet frame.
pub const MAX_DATA: usize = 1440;

const VERSION_1: u8 = 0x40;
const PUSH: u8 = 0x01;
/// `C R TTT SSS`: standard type, TTT = RGB (1) or RGBW (3), SSS = 8 bit (3).
const TYPE_RGB8: u8 = 0x0b;
const TYPE_RGBW8: u8 = 0x1b;
/// Default output device.
const ID_DEFAULT: u8 = 1;

/// The packets for one frame. Only the last one asks the display to show it.
/// `sequence` runs from 1 to 15 and is advanced once per packet.
pub fn packets(data: &[u8], rgbw: bool, sequence: &mut u8) -> Vec<Vec<u8>> {
    let count = data.len().div_ceil(MAX_DATA);
    data.chunks(MAX_DATA)
        .enumerate()
        .map(|(i, chunk)| {
            *sequence = *sequence % 15 + 1;
            let mut p = Vec::with_capacity(10 + chunk.len());
            p.push(VERSION_1 | if i + 1 == count { PUSH } else { 0 });
            p.push(*sequence);
            p.push(if rgbw { TYPE_RGBW8 } else { TYPE_RGB8 });
            p.push(ID_DEFAULT);
            p.extend(((i * MAX_DATA) as u32).to_be_bytes());
            p.extend((chunk.len() as u16).to_be_bytes());
            p.extend(chunk);
            p
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_packet_byte_for_byte() {
        let mut sequence = 0;
        assert_eq!(
            packets(&[1, 2, 3, 4, 5, 6], false, &mut sequence),
            [vec![0x41, 1, 0x0b, 1, 0, 0, 0, 0, 0, 6, 1, 2, 3, 4, 5, 6]]
        );
        assert_eq!(
            packets(&[9; 4], true, &mut sequence)[0][..3],
            [0x41, 2, 0x1b]
        );
    }

    #[test]
    fn long_frames_are_split_and_only_the_last_packet_pushes() {
        let mut sequence = 14;
        let p = packets(&[7; 1500], false, &mut sequence);
        assert_eq!(p.len(), 2);
        // 1440 = 0x05a0, 60 = 0x3c; the sequence skips 0 after 15.
        assert_eq!(p[0][..10], [0x40, 15, 0x0b, 1, 0, 0, 0, 0, 0x05, 0xa0]);
        assert_eq!(p[1][..10], [0x41, 1, 0x0b, 1, 0, 0, 0x05, 0xa0, 0, 0x3c]);
        assert_eq!((p[0].len(), p[1].len()), (1450, 70));
    }
}
