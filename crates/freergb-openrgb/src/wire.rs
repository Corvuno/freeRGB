//! Packet framing and data blocks. All integers are little-endian. Strings
//! carry a 16-bit length that includes the terminating NUL.

/// Highest protocol version this client speaks.
pub const VERSION: u32 = 5;
pub const HEADER_LEN: usize = 16;
/// Far above any real controller block; stops a broken peer from making the
/// service allocate without limit.
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
pub const MAX_CONTROLLERS: u32 = 256;

pub mod id {
    pub const CONTROLLER_COUNT: u32 = 0;
    pub const CONTROLLER_DATA: u32 = 1;
    pub const PROTOCOL_VERSION: u32 = 40;
    pub const SET_CLIENT_NAME: u32 = 50;
    pub const DEVICE_LIST_UPDATED: u32 = 100;
    pub const UPDATE_LEDS: u32 = 1050;
    pub const PROFILE_LIST: u32 = 150;
    pub const PLUGIN_LIST: u32 = 200;
    pub const UPDATE_ZONE_LEDS: u32 = 1051;
    pub const UPDATE_SINGLE_LED: u32 = 1052;
    pub const SET_CUSTOM_MODE: u32 = 1100;
    pub const UPDATE_MODE: u32 = 1101;
}

pub const MODE_PER_LED_COLOR: u32 = 1 << 5;
pub const MODE_AUTOMATIC_SAVE: u32 = 1 << 9;
/// Colour mode "one colour per LED".
pub const COLORS_PER_LED: u32 = 1;
/// Matrix cell without an LED.
pub const NO_LED: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("packet does not start with ORGB")]
    Magic,
    #[error("packet of {0} bytes is too large")]
    TooLarge(usize),
    #[error("data ends inside {0}")]
    Truncated(&'static str),
    #[error("invalid {0}")]
    Invalid(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub device: u32,
    pub packet: u32,
    pub len: usize,
}

impl Header {
    pub fn parse(b: &[u8; HEADER_LEN]) -> Result<Self, WireError> {
        if &b[..4] != b"ORGB" {
            return Err(WireError::Magic);
        }
        let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let len = word(12) as usize;
        if len > MAX_PAYLOAD {
            return Err(WireError::TooLarge(len));
        }
        Ok(Self {
            device: word(4),
            packet: word(8),
            len,
        })
    }
}

pub fn packet(device: u32, packet: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(b"ORGB");
    out.extend_from_slice(&device.to_le_bytes());
    out.extend_from_slice(&packet.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// `UPDATELEDS`: one `[r, g, b]` per LED of the controller.
pub fn update_leds(device: u32, colors: &[[u8; 3]]) -> Vec<u8> {
    let size = 4 + 2 + colors.len() * 4;
    let mut p = Vec::with_capacity(size);
    p.extend_from_slice(&(size as u32).to_le_bytes());
    p.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    for [r, g, b] in colors {
        p.extend_from_slice(&[*r, *g, *b, 0]);
    }
    packet(device, id::UPDATE_LEDS, &p)
}

/// `UPDATEMODE` with a mode block exactly as the server sent it.
pub fn update_mode(device: u32, index: i32, block: &[u8]) -> Vec<u8> {
    let size = 4 + 4 + block.len();
    let mut p = Vec::with_capacity(size);
    p.extend_from_slice(&(size as u32).to_le_bytes());
    p.extend_from_slice(&index.to_le_bytes());
    p.extend_from_slice(block);
    packet(device, id::UPDATE_MODE, &p)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    pub name: String,
    pub flags: u32,
    pub color_mode: u32,
    /// The block as received, to hand the same mode back later.
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matrix {
    pub width: u32,
    pub height: u32,
    /// Zone-relative LED index per cell, row by row; [`NO_LED`] if empty.
    pub cells: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub name: String,
    pub leds: u32,
    pub matrix: Option<Matrix>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controller {
    pub kind: i32,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub serial: String,
    pub location: String,
    pub active_mode: i32,
    pub modes: Vec<Mode>,
    pub zones: Vec<Zone>,
    pub leds: Vec<String>,
    pub colors: Vec<[u8; 3]>,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8], WireError> {
        let end = self.at.checked_add(n).ok_or(WireError::Truncated(what))?;
        let out = self
            .data
            .get(self.at..end)
            .ok_or(WireError::Truncated(what))?;
        self.at = end;
        Ok(out)
    }
    fn u16(&mut self, what: &'static str) -> Result<u16, WireError> {
        let b = self.take(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self, what: &'static str) -> Result<u32, WireError> {
        let b = self.take(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn string(&mut self, what: &'static str) -> Result<String, WireError> {
        let n = self.u16(what)?.into();
        let b = self.take(n, what)?;
        let text = b.split(|c| *c == 0).next().unwrap_or_default();
        Ok(String::from_utf8_lossy(text).into_owned())
    }
    fn colors(&mut self, what: &'static str) -> Result<Vec<[u8; 3]>, WireError> {
        let n = usize::from(self.u16(what)?);
        Ok(self
            .take(n * 4, what)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[r, g, b, _]| [*r, *g, *b])
            .collect())
    }
}

impl Controller {
    /// Parses a controller data block for protocol `version`.
    pub fn parse(data: &[u8], version: u32) -> Result<Self, WireError> {
        let mut r = Reader { data, at: 0 };
        if r.u32("size")? as usize != data.len() {
            return Err(WireError::Invalid("controller block size"));
        }
        let kind = r.u32("type")? as i32;
        let name = r.string("name")?;
        let vendor = if version >= 1 {
            r.string("vendor")?
        } else {
            String::new()
        };
        r.string("description")?;
        let firmware = r.string("version")?;
        let serial = r.string("serial")?;
        let location = r.string("location")?;
        let mode_count = r.u16("mode count")?;
        let active_mode = r.u32("active mode")? as i32;
        let modes = (0..mode_count)
            .map(|_| Self::mode(&mut r, version))
            .collect::<Result<Vec<_>, _>>()?;
        let zones = (0..r.u16("zone count")?)
            .map(|_| Self::zone(&mut r, version))
            .collect::<Result<Vec<_>, _>>()?;
        let leds = (0..r.u16("LED count")?)
            .map(|_| {
                let name = r.string("LED name")?;
                r.u32("LED value")?;
                Ok(name)
            })
            .collect::<Result<Vec<_>, WireError>>()?;
        let colors = r.colors("colours")?;
        // Version 5 appends alternate LED names and flags, which are not used.
        let zone_leds: u64 = zones.iter().map(|z| u64::from(z.leds)).sum();
        if zone_leds > leds.len() as u64 {
            return Err(WireError::Invalid("zone LED counts"));
        }
        let rows: u64 = zones
            .iter()
            .map(|z| z.matrix.as_ref().map_or(1, |m| u64::from(m.height)))
            .sum();
        if rows >= u64::from(u16::MAX) {
            return Err(WireError::Invalid("zone sizes"));
        }
        Ok(Self {
            kind,
            name,
            vendor,
            version: firmware,
            serial,
            location,
            active_mode,
            modes,
            zones,
            leds,
            colors,
        })
    }

    fn mode(r: &mut Reader, version: u32) -> Result<Mode, WireError> {
        let start = r.at;
        let name = r.string("mode name")?;
        r.u32("mode value")?;
        let flags = r.u32("mode flags")?;
        // Speed range, brightness range (3+), colour count range, speed,
        // brightness (3+), direction.
        let skip = if version >= 3 { 9 } else { 6 };
        r.take(skip * 4, "mode parameters")?;
        let color_mode = r.u32("mode colour mode")?;
        r.colors("mode colours")?;
        Ok(Mode {
            name,
            flags,
            color_mode,
            raw: r.data[start..r.at].to_vec(),
        })
    }

    fn zone(r: &mut Reader, version: u32) -> Result<Zone, WireError> {
        let name = r.string("zone name")?;
        r.take(12, "zone type and limits")?;
        let leds = r.u32("zone LED count")?;
        let matrix_len = usize::from(r.u16("matrix size")?);
        let matrix = if matrix_len == 0 {
            None
        } else {
            let height = r.u32("matrix height")?;
            let width = r.u32("matrix width")?;
            let cells = u64::from(width) * u64::from(height);
            if cells == 0 || cells * 4 + 8 != matrix_len as u64 {
                return Err(WireError::Invalid("matrix size"));
            }
            let cells = (0..cells)
                .map(|_| r.u32("matrix"))
                .collect::<Result<Vec<_>, _>>()?;
            Some(Matrix {
                width,
                height,
                cells,
            })
        };
        if version >= 4 {
            for _ in 0..r.u16("segment count")? {
                r.string("segment name")?;
                r.take(12, "segment")?;
            }
        }
        if version >= 5 {
            r.u32("zone flags")?;
        }
        Ok(Zone { name, leds, matrix })
    }

    /// The controller data block for protocol `version`, as a server sends it.
    /// Fields this crate does not keep are sent empty.
    pub fn encode(&self, version: u32) -> Vec<u8> {
        fn text(out: &mut Vec<u8>, s: &str) {
            // The length field has 16 bits and includes the NUL.
            let mut end = s.len().min(usize::from(u16::MAX) - 1);
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            out.extend((end as u16 + 1).to_le_bytes());
            out.extend(&s.as_bytes()[..end]);
            out.push(0);
        }
        fn words(out: &mut Vec<u8>, words: &[u32]) {
            out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        }
        let count = |n: usize| (n as u16).to_le_bytes();
        let mut b = Vec::new();
        words(&mut b, &[self.kind as u32]);
        text(&mut b, &self.name);
        if version >= 1 {
            text(&mut b, &self.vendor);
        }
        for s in [&self.name, &self.version, &self.serial, &self.location] {
            text(&mut b, s);
        }
        b.extend(count(self.modes.len()));
        words(&mut b, &[self.active_mode as u32]);
        for m in &self.modes {
            text(&mut b, &m.name);
            words(&mut b, &[0, m.flags]);
            words(&mut b, &vec![0; if version >= 3 { 9 } else { 6 }]);
            words(&mut b, &[m.color_mode]);
            b.extend(count(0));
        }
        b.extend(count(self.zones.len()));
        for z in &self.zones {
            text(&mut b, &z.name);
            let kind = if z.matrix.is_some() { 2 } else { 1 };
            words(&mut b, &[kind, z.leds, z.leds, z.leds]);
            match &z.matrix {
                Some(m) => {
                    b.extend(count(m.cells.len() * 4 + 8));
                    words(&mut b, &[m.height, m.width]);
                    words(&mut b, &m.cells);
                }
                None => b.extend(count(0)),
            }
            if version >= 4 {
                b.extend(count(0));
            }
            if version >= 5 {
                words(&mut b, &[0]);
            }
        }
        b.extend(count(self.leds.len()));
        for (i, led) in self.leds.iter().enumerate() {
            text(&mut b, led);
            words(&mut b, &[i as u32]);
        }
        b.extend(count(self.colors.len()));
        for [r, g, bl] in &self.colors {
            b.extend([*r, *g, *bl, 0]);
        }
        if version >= 5 {
            b.extend(count(0));
            words(&mut b, &[0]);
        }
        let mut out = ((b.len() + 4) as u32).to_le_bytes().to_vec();
        out.extend(b);
        out
    }

    /// Same device with the same LEDs and modes, whatever it currently shows.
    pub fn same_device(&self, other: &Self) -> bool {
        let modes = |c: &Self| -> Vec<(String, u32)> {
            c.modes.iter().map(|m| (m.name.clone(), m.flags)).collect()
        };
        self.kind == other.kind
            && self.name == other.name
            && self.vendor == other.vendor
            && self.serial == other.serial
            && self.location == other.location
            && self.zones == other.zones
            && self.leds == other.leds
            && modes(self) == modes(other)
    }

    /// Why this controller cannot be driven frame by frame, if so.
    ///
    /// `SETCUSTOMMODE` selects a mode called Direct or Custom. Without one,
    /// OpenRGB may pick a mode that writes flash memory on every change.
    pub fn unsupported(&self) -> Option<&'static str> {
        if self.leds.is_empty() {
            return Some("no LEDs; set the zone size in OpenRGB");
        }
        let direct = ["Direct", "Custom"]
            .iter()
            .find_map(|name| self.modes.iter().find(|m| m.name == *name));
        match direct {
            None => Some("no Direct mode in OpenRGB"),
            Some(m) if m.flags & MODE_AUTOMATIC_SAVE != 0 => {
                Some("its Direct mode saves every change to the device")
            }
            Some(m) if m.flags & MODE_PER_LED_COLOR == 0 => {
                Some("its Direct mode has no colour per LED")
            }
            Some(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written out by hand from the protocol tables, independent of `sim`.
    fn block(version: u32) -> Vec<u8> {
        let mut b: Vec<u8> = vec![2, 0, 0, 0]; // GPU
        b.extend(b"\x04\0GPU\0");
        if version >= 1 {
            b.extend(b"\x03\0AB\0");
        }
        b.extend(b"\x01\0\0"); // description
        b.extend(b"\x03\x001\x30\0"); // version "10"
        b.extend(b"\x01\0\0"); // serial
        b.extend(b"\x05\0I2C:\0"); // location
        b.extend([1, 0, 0, 0, 0, 0]); // one mode, active 0
        b.extend(b"\x07\0Direct\0");
        b.extend([9, 0, 0, 0]); // value
        b.extend([0x20, 0, 0, 0]); // flags: per LED
        b.extend(vec![0; if version >= 3 { 36 } else { 24 }]);
        b.extend([1, 0, 0, 0]); // colour mode
        b.extend([0, 0]); // no mode colours
        b.extend([1, 0]); // one zone
        b.extend(b"\x02\0Z\0");
        b.extend([2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0]);
        b.extend([16, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        if version >= 4 {
            b.extend([1, 0]);
            b.extend(b"\x02\0S\0");
            b.extend([0; 12]);
        }
        if version >= 5 {
            b.extend([0; 4]);
        }
        b.extend([2, 0]);
        b.extend(b"\x02\0a\0\0\0\0\0\x02\0b\0\0\0\0\0");
        b.extend([2, 0, 1, 2, 3, 0, 4, 5, 6, 0]);
        if version >= 5 {
            b.extend([0, 0, 0, 0, 0, 0]);
        }
        let mut out = ((b.len() + 4) as u32).to_le_bytes().to_vec();
        out.extend(b);
        out
    }

    #[test]
    fn controller_blocks_parse_in_every_version() {
        for version in 0..=VERSION {
            let c = Controller::parse(&block(version), version).unwrap();
            assert_eq!((c.kind, c.name.as_str()), (2, "GPU"), "v{version}");
            assert_eq!(c.vendor, if version >= 1 { "AB" } else { "" });
            assert_eq!((c.version.as_str(), c.location.as_str()), ("10", "I2C:"));
            assert_eq!(c.leds, ["a", "b"]);
            assert_eq!(c.colors, [[1, 2, 3], [4, 5, 6]]);
            assert_eq!(c.zones[0].matrix.as_ref().unwrap().cells, [1, 0]);
            assert_eq!(c.modes[0].color_mode, COLORS_PER_LED);
            assert_eq!(c.unsupported(), None);
        }
    }

    #[test]
    fn damaged_blocks_are_errors_and_never_panic() {
        let good = block(5);
        for end in 0..good.len() {
            assert!(Controller::parse(&good[..end], 5).is_err());
            // Also with a size field that matches the shortened data.
            if end >= 4 {
                let mut cut = good[..end].to_vec();
                cut[..4].copy_from_slice(&(end as u32).to_le_bytes());
                let _ = Controller::parse(&cut, 5);
            }
        }
        for i in 4..good.len() {
            let mut bad = good.clone();
            bad[i] = 0xff;
            let _ = Controller::parse(&bad, 5);
        }
    }

    #[test]
    fn encoded_blocks_parse_again_in_every_version() {
        let original = Controller::parse(&block(5), 5).unwrap();
        for version in 0..=VERSION {
            let c = Controller::parse(&original.encode(version), version).unwrap();
            assert_eq!(
                (c.name, c.leds, c.colors),
                (
                    original.name.clone(),
                    original.leds.clone(),
                    original.colors.clone()
                )
            );
            assert_eq!(c.zones, original.zones, "v{version}");
            assert_eq!(c.modes[0].name, "Direct");
        }
    }

    #[test]
    fn packets_match_the_documented_bytes() {
        assert_eq!(
            update_leds(3, &[[1, 2, 3], [255, 0, 9]]),
            b"ORGB\x03\0\0\0\x1a\x04\0\0\x0e\0\0\0\x0e\0\0\0\x02\0\x01\x02\x03\0\xff\0\x09\0"
        );
        assert_eq!(
            update_mode(1, 2, b"xy"),
            b"ORGB\x01\0\0\0\x4d\x04\0\0\x0a\0\0\0\x0a\0\0\0\x02\0\0\0xy"
        );
        let mut header = [0; HEADER_LEN];
        header.copy_from_slice(&packet(7, 40, &[])[..]);
        assert_eq!(
            Header::parse(&header).unwrap(),
            Header {
                device: 7,
                packet: 40,
                len: 0
            }
        );
        header[12..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            Header::parse(&header),
            Err(WireError::TooLarge(_))
        ));
        header[0] = b'X';
        assert_eq!(Header::parse(&header), Err(WireError::Magic));
    }

    #[test]
    fn only_harmless_direct_modes_are_streamed() {
        let mut c = Controller::parse(&block(5), 5).unwrap();
        c.modes[0].flags |= MODE_AUTOMATIC_SAVE;
        assert!(c.unsupported().unwrap().contains("saves"));
        c.modes[0].flags = 0;
        assert!(c.unsupported().is_some());
        c.modes[0].name = "Static".into();
        assert!(c.unsupported().unwrap().contains("no Direct"));
        c.leds.clear();
        assert!(c.unsupported().unwrap().contains("zone size"));
    }
}
