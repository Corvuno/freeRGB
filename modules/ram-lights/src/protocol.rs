// SPDX-License-Identifier: GPL-2.0-or-later
//! The conversation with freeRGB: one line of text each way.
//!
//! | freeRGB | answer |
//! |---|---|
//! | `hello 1` | `sticks 71:8 73:8`, `none` or `shared` |
//! | `light 71 rrggbb...` | `ok` |
//! | `release 71` | `ok` |
//! | `alive`, every second | `ok` |
//!
//! Any of them can also be answered with `lost`, `busy <programs>`,
//! `stopped <reason>` or `refused`. After the first three, freeRGB hangs up.

/// Longest line accepted, room for far more than ten lights.
pub const MAX_LINE: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Hello,
    Light(u8, Vec<[u8; 3]>),
    Release(u8),
    Alive,
}

pub fn parse(line: &str) -> Option<Ask> {
    let mut words = line.split(' ');
    let address = |word: Option<&str>| {
        word.filter(|w| w.len() == 2 && w.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|w| u8::from_str_radix(w, 16).ok())
    };
    let ask = match words.next()? {
        "hello" if words.next() == Some("1") => Ask::Hello,
        "alive" => Ask::Alive,
        "release" => Ask::Release(address(words.next())?),
        "light" => {
            let address = address(words.next())?;
            let hex = words.next()?.as_bytes();
            if hex.len() % 6 != 0 || !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let digit = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            let bytes: Vec<u8> = hex
                .chunks(2)
                .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
                .collect();
            Ask::Light(
                address,
                bytes.chunks(3).map(|c| [c[0], c[1], c[2]]).collect(),
            )
        }
        _ => return None,
    };
    words.next().is_none().then_some(ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_understood_or_refused_whole() {
        assert_eq!(parse("hello 1"), Some(Ask::Hello));
        assert_eq!(parse("alive"), Some(Ask::Alive));
        assert_eq!(parse("release 73"), Some(Ask::Release(0x73)));
        assert_eq!(
            parse("light 71 ff8000010203"),
            Some(Ask::Light(0x71, vec![[255, 128, 0], [1, 2, 3]]))
        );
        for bad in [
            "",
            "hello",
            "hello 2",
            "alive now",
            "light 71",
            "light 71 ff80",
            "light 71 ff80zz",
            "light 171 ff8000",
            "light +1 ff8000",
            "light 71 ff8000 ff8000",
            "release",
            "save",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
