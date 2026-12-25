//! Motherboard RGB settings (docs/MAINBOARD_RGB.md): the global "manage
//! motherboard RGB" switch and, per controller, the LED count and name of each
//! addressable header. Per-user config file `mainboard-rgb.json`, edited from
//! both GUIs over RPC. The daemon's `--enable-asus-aura`/`--asus-argb-leds`
//! flags remain as a test override.
use freergb_core::{Balance, Orientation, Region};
use freergb_protocols::mainboard_headers::{ColorOrder, Fallback, HeaderReport, ReportCell};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Largest settings table: IT5711 has four external and two onboard channels.
pub const MAX_HEADERS: usize = 6;
pub const MAX_LEDS: u16 = 512;
pub const MAX_CONTROLLERS: usize = 8;
const MAX_NAME: usize = 40;
/// Parts wired in a row to one header.
pub const MAX_PARTS: usize = 24;
/// How long `light` shows a run of LEDs.
const LIGHT_TIME: Duration = Duration::from_secs(8);
/// What stays of the effect on the other parts while one shows its corner.
const CORNER_REST: f32 = 0.1;
/// Common ARGB fan LED counts offered as presets.
pub const FAN_PRESETS: [u16; 4] = [8, 12, 16, 18];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    #[serde(default)]
    pub leds: u16,
    #[serde(default, rename = "type", skip_serializing_if = "is_default")]
    pub kind: HeaderType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<freergb_core::Region>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Colour byte order of the attached strip.
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: ColorOrder,
    /// Share of each channel in mixed colours, for LEDs that show one too strongly.
    #[serde(default, skip_serializing_if = "is_default")]
    pub balance: Balance,
    /// What the header shows once freeRGB releases it (ASUS Aura only).
    #[serde(default, skip_serializing_if = "is_default")]
    pub fallback: Fallback,
    /// What is wired to the header, in the order of the data line. Each part
    /// has a place of its own on the canvas; LEDs behind the last one stay dark.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

/// A fan, pump, strip or graphics card on a header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub kind: PartKind,
    pub name: String,
    pub leds: u16,
    #[serde(default)]
    pub region: Region,
    #[serde(default, skip_serializing_if = "is_default")]
    pub orientation: Orientation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartKind {
    Fan,
    Pump,
    Strip,
    Card,
}

impl Part {
    /// Canvas position of the LED `index`: fans and pumps are a ring, the
    /// others a line.
    fn position(&self, index: usize) -> (f32, f32) {
        let (x, y) = self.turned(index);
        (
            self.region.x + x * self.region.w,
            self.region.y + y * self.region.h,
        )
    }

    fn ring(&self) -> bool {
        matches!(self.kind, PartKind::Fan | PartKind::Pump)
    }

    /// Place of the LED `index` within the part, as it is turned.
    fn turned(&self, index: usize) -> (f32, f32) {
        let leds = usize::from(self.leds);
        let (x, y) = if self.ring() {
            freergb_core::ring_position(index, leds)
        } else {
            freergb_core::line_position(index, leds)
        };
        self.orientation.apply(x, y)
    }

    /// The colours that show which corner of the part is the lower right one.
    fn corner(&self) -> Vec<freergb_core::Rgb> {
        let places: Vec<_> = (0..usize::from(self.leds))
            .map(|i| self.turned(i))
            .collect();
        let marks = freergb_core::corner_marks(&places, self.ring());
        marks.into_iter().map(mark_color).collect()
    }
}

fn mark_color(mark: freergb_core::Mark) -> freergb_core::Rgb {
    match mark {
        freergb_core::Mark::Off => freergb_core::Rgb::BLACK,
        freergb_core::Mark::Corner => freergb_core::Rgb::WHITE,
        freergb_core::Mark::Next => freergb_core::Rgb::GREEN,
    }
}

/// Where the LEDs of each part start within the header.
fn part_starts(parts: &[Part]) -> Vec<usize> {
    let mut next = 0;
    let start = |part: &Part| {
        let start = next;
        next += usize::from(part.leds);
        start
    };
    parts.iter().map(start).collect()
}

/// A part as `devices.list` reports it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlacedPart {
    /// Index of the header and of the part in the settings.
    pub header: usize,
    pub part: usize,
    /// First LED within the whole controller.
    pub start: usize,
    #[serde(flatten)]
    pub spec: Part,
}

/// LEDs of a controller that belong to none of the configured headers: the
/// lights on the motherboard itself and what hangs on its fixed channel.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Onboard {
    pub leds: Vec<usize>,
    /// Where they are on the canvas while the headers have parts.
    pub region: Region,
}

/// A board that covers the whole canvas has not been given a place yet.
pub fn onboard_place(region: Region) -> Region {
    if region == Region::FULL {
        Region {
            x: 0.4,
            y: 0.42,
            w: 0.2,
            h: 0.16,
        }
    } else {
        region
    }
}

/// Place of one part, as a named layout stores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    #[serde(default)]
    pub region: Region,
    #[serde(default)]
    pub orientation: Orientation,
}

struct Light {
    key: String,
    /// `None` for the lights of the board itself.
    header: Option<usize>,
    leds: std::ops::Range<usize>,
    /// Shows how this part is turned instead of where the run starts and ends.
    corner: Option<usize>,
    since: Instant,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeaderType {
    Rgb,
    #[default]
    Argb,
}

pub fn header_limit(key: &str) -> usize {
    if key == "048d:5711" {
        6
    } else {
        4
    }
}

/// USB controller key for built-in and brokered module device IDs.
pub fn device_key(id: &str) -> Option<String> {
    let parts: Vec<_> = id.split(':').collect();
    let at = match parts.first().copied()? {
        "hid" => 1,
        "module" => 2,
        _ => return None,
    };
    let vid = *parts.get(at)?;
    let pid = *parts.get(at + 1)?;
    let supported = match parts[0] {
        "module" => matches!(
            parts.get(1).copied(),
            Some("msi-motherboard" | "asus-aura-usb" | "asus-aura-core" | "gigabyte-rgbfusion2")
        ),
        _ => matches!(
            (vid, pid),
            ("0b05", "18f3" | "1939" | "19af" | "1aa6" | "1bed")
                | ("048d", "5702" | "8297" | "5711" | "8950")
                | ("0414", "a100")
                | ("26ce", "01a2" | "01a6")
        ),
    };
    supported.then(|| format!("{vid}:{pid}"))
}

fn zone_label(name: &str) -> &str {
    name.rsplit_once(" LED ")
        .filter(|(_, suffix)| {
            suffix
                .chars()
                .all(|c| c.is_ascii_digit() || c == '[' || c == ']')
        })
        .map_or_else(
            || name.strip_suffix(" LED").unwrap_or(name),
            |(zone, _)| zone,
        )
}

/// Resolve adapter-named contiguous zones without assuming that onboard LEDs
/// or absent headers occupy a configured slot. ASRock's layout interleaves them.
fn header_ranges(
    key: &str,
    layout: &freergb_core::LedLayout,
    headers: &[Header],
) -> Vec<Option<(usize, usize)>> {
    let mut groups: Vec<(String, usize, usize)> = Vec::new();
    for (i, led) in layout.leds.iter().enumerate() {
        let name = zone_label(&led.name);
        if groups.last().is_some_and(|g| g.0 == name) {
            groups.last_mut().unwrap().2 += 1;
        } else {
            groups.push((name.to_owned(), i, 1));
        }
    }
    groups.retain(|g| {
        !(key.starts_with("1462:") || key.starts_with("0db0:"))
            || !g.0.to_lowercase().contains("onboard")
    });
    if key.starts_with("26ce:") || key.starts_with("048d:") || key == "0414:a100" {
        headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let default = format!("ARGB header {}", i + 1);
                groups
                    .iter()
                    .find(|g| g.0 == h.name.as_deref().unwrap_or(&default))
                    .map(|g| (g.1, g.2))
                    .or_else(|| {
                        // New Fusion variants can expose firmware channel names.
                        // Their driven zones are contiguous in configured slot order.
                        if !key.starts_with("26ce:") && h.leds > 0 {
                            let at = headers[..i].iter().filter(|h| h.leds > 0).count();
                            groups.get(at).map(|g| (g.1, g.2))
                        } else {
                            None
                        }
                    })
            })
            .collect()
    } else {
        groups.into_iter().map(|g| Some((g.1, g.2))).collect()
    }
}

pub fn fixed_headers(layout: &freergb_core::LedLayout) -> Vec<Value> {
    let mut groups: Vec<(String, usize)> = Vec::new();
    for led in &layout.leds {
        let name = zone_label(&led.name);
        if name.to_lowercase().contains("onboard") {
            continue;
        }
        if groups.last().is_some_and(|g| g.0 == name) {
            groups.last_mut().unwrap().1 += 1;
        } else {
            groups.push((name.to_owned(), 1));
        }
    }
    groups.into_iter().take(4).map(|(name,count)| json!({"name":name,"leds":count,"type":if name.starts_with("JRGB") { "rgb" } else { "argb" }})).collect()
}

/// The LEDs that are in none of the ranges.
fn outside(ranges: &[Option<(usize, usize)>], leds: usize) -> Vec<usize> {
    let ranges: Vec<_> = ranges.iter().flatten().collect();
    let within = |led: &usize| ranges.iter().any(|(s, n)| (*s..s + n).contains(led));
    (0..leds).filter(|led| !within(led)).collect()
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Global switch; on by default. Off leaves every motherboard controller alone.
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// By controller key `vvvv:pppp` (lower-case hex USB IDs).
    #[serde(default)]
    pub controllers: BTreeMap<String, Vec<Header>>,
}
fn enabled() -> bool {
    true
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            controllers: BTreeMap::new(),
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_NAME
        && !name.chars().any(char::is_control)
}

fn validate_parts(header: &Header) -> Result<(), String> {
    let parts = &header.parts;
    if parts.is_empty() {
        return Ok(());
    }
    if header.kind == HeaderType::Rgb {
        return Err("Only ARGB headers can have parts".into());
    }
    if parts.len() > MAX_PARTS {
        return Err(format!("At most {MAX_PARTS} parts per header"));
    }
    for part in parts {
        if !valid_name(&part.name) {
            return Err("Part names must be 1..40 printable characters".into());
        }
        if part.leds == 0 || !part.region.is_valid() {
            return Err(format!("{}: needs LEDs and a valid place", part.name));
        }
    }
    let used: usize = parts.iter().map(|p| usize::from(p.leds)).sum();
    if used > usize::from(header.leds) {
        return Err(format!(
            "The parts have {used} LEDs, the header only {}",
            header.leds
        ));
    }
    Ok(())
}

pub fn key(vid: u16, pid: u16) -> String {
    format!("{vid:04x}:{pid:04x}")
}

impl Settings {
    /// Whether the controllers have to be opened again to go from `self` to
    /// `next`. Parts and balance only decide which colour each LED gets.
    pub fn rewires(&self, next: &Settings) -> bool {
        let wiring = |settings: &Settings| {
            let mut settings = settings.clone();
            for header in settings.controllers.values_mut().flatten() {
                header.region = None;
                header.parts.clear();
                header.balance = Balance::default();
            }
            settings
        };
        wiring(self) != wiring(next)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.controllers.len() > MAX_CONTROLLERS {
            return Err("Too many motherboard RGB controllers".into());
        }
        for (key, headers) in &self.controllers {
            let valid_key = key.len() == 9
                && key.as_bytes()[4] == b':'
                && key
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 4 || matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            if !valid_key {
                return Err(format!("Invalid controller key {key:?}"));
            }
            if headers.len() > header_limit(key) {
                return Err(format!("At most {} headers for {key}", header_limit(key)));
            }
            for header in headers {
                if header.region.is_some_and(|r| !r.is_valid()) {
                    return Err("Invalid header canvas region".into());
                }
                if header.kind == HeaderType::Rgb && header.leds > 1 {
                    return Err("RGB headers have one colour slot".into());
                }
                if header.leds > MAX_LEDS {
                    return Err(format!("ARGB LED counts must be 0..={MAX_LEDS}"));
                }
                if !header.balance.is_valid() {
                    return Err("Colour balance and brightness must be 0..=100 percent".into());
                }
                validate_parts(header)?;
                if let Some(name) = &header.name {
                    if !valid_name(name) {
                        return Err("Header names must be 1..40 printable characters".into());
                    }
                }
            }
        }
        Ok(())
    }
    /// LED counts and names for `N` headers of one controller (missing = 0/default).
    pub fn headers<const N: usize>(&self, vid: u16, pid: u16) -> ([u16; N], [Option<String>; N]) {
        let mut leds = [0; N];
        let mut names: [Option<String>; N] = std::array::from_fn(|_| None);
        if let Some(headers) = self.controllers.get(&key(vid, pid)) {
            for (index, header) in headers.iter().take(N).enumerate() {
                leds[index] = if header.kind == HeaderType::Rgb {
                    header.leds.min(1)
                } else {
                    header.leds
                };
                names[index] = header.name.clone();
            }
        }
        (leds, names)
    }
    /// Colour order and release fallback for `N` headers (missing = defaults).
    pub fn header_options<const N: usize>(
        &self,
        vid: u16,
        pid: u16,
    ) -> ([ColorOrder; N], [Fallback; N]) {
        let mut orders = [ColorOrder::default(); N];
        let mut fallbacks = [Fallback::default(); N];
        if let Some(headers) = self.controllers.get(&key(vid, pid)) {
            for (index, header) in headers.iter().take(N).enumerate() {
                orders[index] = header.order;
                fallbacks[index] = header.fallback;
            }
        }
        (orders, fallbacks)
    }
}

#[derive(Default)]
pub struct MainboardRgb {
    settings: Settings,
    path: Option<PathBuf>,
    error: Option<String>,
    /// Running vendor software last seen by the hardware scan.
    vendor_software: Vec<&'static str>,
    /// Header tables the adapters read on their last connect, by controller key.
    reports: BTreeMap<String, ReportCell>,
    test: Option<(String, usize, std::time::Instant)>,
    light: Option<Light>,
    /// The header that is being matched to the other parts.
    matching: Option<Matching>,
}

/// One header shows a colour with a correction that is not saved yet.
pub struct Matching {
    pub key: String,
    pub header: usize,
    pub balance: Balance,
    pub color: freergb_core::Rgb,
}

impl MainboardRgb {
    /// Shows a run of LEDs of a saved header in white, the first one green and
    /// the last one red, with the other headers dark. This finds a part and
    /// counts its LEDs, so the run may differ from the saved parts. An empty
    /// run ends it.
    pub fn light(
        &mut self,
        key: String,
        header: usize,
        start: usize,
        count: usize,
    ) -> Result<(), String> {
        if !self.settings.enabled || !self.vendor_software.is_empty() {
            return Err("Close vendor lighting software and enable Headers first".into());
        }
        let saved = self
            .settings
            .controllers
            .get(&key)
            .and_then(|h| h.get(header))
            .map_or(0, |h| usize::from(h.leds));
        let end = start.saturating_add(count);
        if count == 0 {
            self.light = None;
            return Ok(());
        }
        if end > saved {
            return Err("Save the header before lighting its parts".into());
        }
        self.light = Some(Light {
            key,
            header: Some(header),
            leds: start..end,
            corner: None,
            since: Instant::now(),
        });
        Ok(())
    }

    /// Lights what belongs to no header and dims the rest.
    pub fn light_onboard(&mut self, key: String) -> Result<(), String> {
        self.light(key.clone(), 0, 0, 0)?;
        self.light = Some(Light {
            key,
            header: None,
            leds: 0..0,
            corner: None,
            since: Instant::now(),
        });
        Ok(())
    }

    /// Shows how a part is turned on the layout: its lower right corner in
    /// white and the LEDs after it in green. The other parts are dimmed.
    pub fn light_corner(&mut self, key: String, header: usize, part: usize) -> Result<(), String> {
        let headers = self.settings.controllers.get(&key);
        let parts = headers.and_then(|h| h.get(header)).map(|h| &h.parts);
        let leds = parts.and_then(|parts| {
            let start: usize = parts.iter().take(part).map(|p| usize::from(p.leds)).sum();
            Some(start..start + usize::from(parts.get(part)?.leds))
        });
        let leds = leds.ok_or("No such part")?;
        self.light(key, header, leds.start, leds.len())?;
        if let Some(light) = &mut self.light {
            light.corner = Some(part);
        }
        Ok(())
    }

    /// Moves or turns one part and saves it; the controller keeps running.
    pub fn place(
        &mut self,
        key: &str,
        header: usize,
        part: usize,
        region: Option<Region>,
        orientation: Option<Orientation>,
    ) -> Result<(), String> {
        let mut next = self.settings.clone();
        let target = next
            .controllers
            .get_mut(key)
            .and_then(|h| h.get_mut(header))
            .and_then(|h| h.parts.get_mut(part))
            .ok_or("No such part")?;
        target.region = region.unwrap_or(target.region);
        target.orientation = orientation.unwrap_or(target.orientation);
        self.store(next)
    }

    /// Takes over the headers of a named layout; `true` if the controllers have
    /// to be opened again. A board that the layout does not know gets the
    /// headers of its only unknown board, so that a layout works on another PC.
    pub fn set_headers(
        &mut self,
        saved: &BTreeMap<String, Vec<Header>>,
        boards: &[String],
    ) -> Result<bool, String> {
        let mut next = self.settings.clone();
        let unused: Vec<_> = saved.keys().filter(|key| !boards.contains(key)).collect();
        let without: Vec<_> = boards.iter().filter(|b| !saved.contains_key(*b)).collect();
        for (key, headers) in saved {
            let target = match (&unused[..], &without[..]) {
                ([only], [board]) if *only == key => *board,
                _ => key,
            };
            let mut headers = headers.clone();
            headers.truncate(header_limit(target));
            next.controllers.insert(target.clone(), headers);
        }
        if next == self.settings {
            return Ok(false);
        }
        self.save(next)
    }

    /// Takes over the places of a named layout. Parts it does not know stay.
    pub fn set_places(&mut self, places: &BTreeMap<String, Place>) -> Result<(), String> {
        let mut next = self.settings.clone();
        for (key, headers) in &mut next.controllers {
            for (h, header) in headers.iter_mut().enumerate() {
                for (p, part) in header.parts.iter_mut().enumerate() {
                    if let Some(place) = places.get(&format!("{key}/{h}/{p}")) {
                        part.region = place.region;
                        part.orientation = place.orientation;
                    }
                }
            }
        }
        if next == self.settings {
            return Ok(());
        }
        self.store(next)
    }

    /// First LED and LED count of each configured header within the layout.
    fn ranges(
        &self,
        key: &str,
        layout: &freergb_core::LedLayout,
        headers: &[Header],
    ) -> Vec<Option<(usize, usize)>> {
        let report = self.reports.get(key).and_then(|c| c.lock().ok()?.clone());
        let mut ranges: Vec<_> = match report {
            Some(report) => report
                .headers
                .iter()
                .map(|h| h.start.map(|s| (s, h.count)))
                .collect(),
            None => header_ranges(key, layout, headers),
        };
        ranges.resize(headers.len(), None);
        for range in &mut ranges {
            *range = range.filter(|(start, count)| {
                *count > 0 && start.saturating_add(*count) <= layout.len()
            });
        }
        ranges
    }

    /// The parts on the headers of one controller that has this layout.
    pub fn parts(&self, key: &str, layout: &freergb_core::LedLayout) -> Vec<PlacedPart> {
        let Some(headers) = self.settings.controllers.get(key) else {
            return Vec::new();
        };
        if headers.iter().all(|h| h.parts.is_empty()) {
            return Vec::new();
        }
        let ranges = self.ranges(key, layout, headers);
        let mut out = Vec::new();
        for (h, (header, range)) in headers.iter().zip(ranges).enumerate() {
            let Some((first, count)) = range else {
                continue;
            };
            for (p, (part, start)) in header
                .parts
                .iter()
                .zip(part_starts(&header.parts))
                .enumerate()
            {
                if start + usize::from(part.leds) <= count {
                    out.push(PlacedPart {
                        header: h,
                        part: p,
                        start: first + start,
                        spec: part.clone(),
                    });
                }
            }
        }
        out
    }

    pub fn start_test(&mut self, key: String, index: usize) -> Result<(), String> {
        if !self.settings.enabled || !self.vendor_software.is_empty() {
            return Err("Close vendor lighting software and enable Headers first".into());
        }
        if index >= header_limit(&key)
            || self
                .settings
                .controllers
                .get(&key)
                .and_then(|h| h.get(index))
                .is_none_or(|h| h.leds == 0)
        {
            return Err("Save an enabled header before testing".into());
        }
        self.test = Some((key, index, std::time::Instant::now()));
        Ok(())
    }

    /// Apply header placement and colour order before device correction/protocol encoding.
    /// Built-in reports are authoritative; older adapters expose named contiguous zones.
    /// Colours the configured headers. `sample(led, x, y)` returns the canvas
    /// colour for a header with a region of its own, or `None` to keep the
    /// colour that is already in `frame`.
    pub fn apply(
        &self,
        key: &str,
        layout: &freergb_core::LedLayout,
        (region, orientation): (Region, Orientation),
        sample: impl Fn(usize, f32, f32) -> Option<freergb_core::Rgb>,
        frame: &mut freergb_core::Frame,
    ) {
        use freergb_core::Rgb;
        let Some(headers) = self.settings.controllers.get(key) else {
            return;
        };
        let ranges = self.ranges(key, layout, headers);
        let light = self
            .light
            .as_ref()
            .filter(|l| l.key == key && l.since.elapsed() < LIGHT_TIME);
        // Computed for every picture, so that it follows while the part is turned.
        let corner = light.and_then(|l| {
            let part = headers.get(l.header?)?.parts.get(l.corner?)?;
            Some(part.corner())
        });
        for (i, header) in headers.iter().enumerate() {
            if header.leds == 0 {
                continue;
            }
            let Some((start, count)) = ranges[i] else {
                continue;
            };
            if start + count > frame.len() {
                continue;
            }
            let mut places = header
                .parts
                .iter()
                .flat_map(|p| (0..usize::from(p.leds)).map(|led| p.position(led)));
            for (n, color) in frame.colors_mut()[start..start + count]
                .iter_mut()
                .enumerate()
            {
                if !header.parts.is_empty() {
                    let place = places.next();
                    let (x, y) = place.unwrap_or_default();
                    if let Some(c) = sample(start + n, x, y) {
                        // Nothing is connected behind the last part.
                        *color = if place.is_some() { c } else { Rgb::BLACK };
                    }
                } else if let Some(r) = header.region {
                    let x = if header.kind == HeaderType::Rgb {
                        0.5
                    } else {
                        (n as f32 + 0.5) / count as f32
                    };
                    if let Some(c) = sample(start + n, r.x + x * r.w, r.y + 0.5 * r.h) {
                        *color = c;
                    }
                }
                if let Some(m) = &self.matching {
                    if m.key == key && m.header == i {
                        *color = m.color;
                    }
                }
                if self
                    .test
                    .as_ref()
                    .is_some_and(|(k, h, at)| k == key && *h == i && at.elapsed().as_secs() < 6)
                {
                    let phase = self.test.as_ref().unwrap().2.elapsed().as_secs() as usize / 2;
                    *color = [Rgb::RED, Rgb::GREEN, Rgb::BLUE][phase.min(2)];
                }
                if let Some(light) = light {
                    let other = light.header != Some(i) || !light.leds.contains(&n);
                    *color = if light.header.is_none() {
                        color.scaled(CORNER_REST)
                    } else if let Some(corner) = &corner {
                        if other {
                            color.scaled(CORNER_REST)
                        } else {
                            corner[n - light.leds.start]
                        }
                    } else if other {
                        Rgb::BLACK
                    } else if n == light.leds.start {
                        Rgb::GREEN
                    } else if n + 1 == light.leds.end {
                        Rgb::RED
                    } else {
                        Rgb::WHITE
                    };
                }
                // ASUS already applies this option in its adapter.
                if !key.starts_with("0b05:") {
                    let [r, g, b] = header.order.bytes(*color);
                    *color = Rgb::new(r, g, b);
                }
            }
        }
        let placed = headers.iter().any(|h| !h.parts.is_empty());
        if !placed && light.is_none() {
            return;
        }
        let onboard = outside(&ranges, frame.len());
        let region = onboard_place(region);
        for (i, led) in onboard.iter().enumerate() {
            let color = &mut frame.colors_mut()[*led];
            if placed {
                let (x, y) = freergb_core::line_position(i, onboard.len());
                let (x, y) = orientation.apply(x, y);
                let place = (region.x + x * region.w, region.y + y * region.h);
                if let Some(c) = sample(*led, place.0, place.1) {
                    *color = c;
                }
            }
            if let Some(light) = light {
                *color = if light.header.is_none() {
                    Rgb::WHITE
                } else if corner.is_some() {
                    color.scaled(CORNER_REST)
                } else {
                    Rgb::BLACK
                };
            }
        }
    }

    /// The LEDs outside of the headers; `None` for a controller without any
    /// configured header, where every LED is just a LED of the device.
    pub fn onboard(
        &self,
        key: &str,
        layout: &freergb_core::LedLayout,
        region: Region,
    ) -> Option<Onboard> {
        let headers = self.settings.controllers.get(key)?;
        let ranges = self.ranges(key, layout, headers);
        ranges.iter().any(Option::is_some).then(|| Onboard {
            leds: outside(&ranges, layout.len()),
            region: onboard_place(region),
        })
    }

    /// Shows one colour on everything that is wired to a header.
    pub fn fill_headers(
        &self,
        key: &str,
        layout: &freergb_core::LedLayout,
        frame: &mut freergb_core::Frame,
        color: freergb_core::Rgb,
    ) {
        let headers = self.settings.controllers.get(key);
        let headers = headers.map(Vec::as_slice).unwrap_or_default();
        for (start, count) in self.ranges(key, layout, headers).into_iter().flatten() {
            if let Some(leds) = frame.colors_mut().get_mut(start..start + count) {
                leds.fill(color);
            }
        }
    }

    /// Shows a header that is being matched, or ends that.
    pub fn set_matching(&mut self, matching: Option<Matching>) -> Result<(), String> {
        if let Some(m) = &matching {
            let header = (self.settings.controllers.get(&m.key)).and_then(|h| h.get(m.header));
            if header.is_none_or(|h| h.leds == 0) {
                return Err("Save the header before matching its colours".into());
            }
        }
        self.matching = matching;
        Ok(())
    }

    /// Stores the balance of one header.
    pub fn set_balance(
        &mut self,
        key: &str,
        header: usize,
        balance: Balance,
    ) -> Result<(), String> {
        let mut next = self.settings.clone();
        let target = next
            .controllers
            .get_mut(key)
            .and_then(|h| h.get_mut(header));
        let Some(target) = target.filter(|h| h.leds > 0) else {
            return Err("Save the header before changing its colours".into());
        };
        target.balance = balance;
        self.store(next)
    }

    /// Balances the finished colours, right before they are sent: each header by
    /// its own balance, everything else by that of the board. The preview
    /// of the app keeps the colours that were chosen.
    pub fn balance(
        &self,
        key: &str,
        layout: &freergb_core::LedLayout,
        board: Balance,
        frame: &mut freergb_core::Frame,
    ) {
        let headers = self.settings.controllers.get(key);
        let headers = headers.map(Vec::as_slice).unwrap_or_default();
        if is_default(&board)
            && self.matching.is_none()
            && headers.iter().all(|h| is_default(&h.balance))
        {
            return;
        }
        let mut onboard = vec![true; frame.len()];
        for (index, (header, range)) in headers
            .iter()
            .zip(self.ranges(key, layout, headers))
            .enumerate()
        {
            let Some((start, count)) = range else {
                continue;
            };
            let wired = |balance: Balance| {
                // `apply` already put the channels of other boards in wire order.
                if key.starts_with("0b05:") {
                    return balance;
                }
                balance.reordered(header.order.bytes(freergb_core::Rgb::new(0, 1, 2)))
            };
            let own = match &self.matching {
                Some(m) if m.key == key && m.header == index => m.balance,
                _ => header.balance,
            };
            let own = wired(own);
            if let Some(colors) = frame.colors_mut().get_mut(start..start + count) {
                for color in colors {
                    *color = own.apply(*color);
                }
                onboard[start..start + count].fill(false);
            }
        }
        for (color, onboard) in frame.colors_mut().iter_mut().zip(onboard) {
            if onboard {
                *color = board.apply(*color);
            }
        }
    }

    pub fn with_file(mut self, path: PathBuf) -> Self {
        let mut bytes = Vec::new();
        match std::fs::File::open(&path).and_then(|f| f.take(256 * 1024).read_to_end(&mut bytes)) {
            Ok(_) => match serde_json::from_slice::<Settings>(&bytes) {
                Ok(settings) if settings.validate().is_ok() => self.settings = settings,
                _ => self.error = Some("Invalid mainboard-rgb.json ignored".into()),
            },
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => self.error = Some(e.to_string()),
            Err(_) => {}
        }
        self.path = Some(path);
        self
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn set_vendor_software(&mut self, running: Vec<&'static str>) {
        self.vendor_software = running;
    }
    pub fn vendor_software(&self) -> &[&'static str] {
        &self.vendor_software
    }
    /// Slot an adapter fills with what its controller reports (shown as "detected").
    pub fn report_cell(&mut self, vid: u16, pid: u16) -> ReportCell {
        self.reports.entry(key(vid, pid)).or_default().clone()
    }
    fn detected(&self) -> BTreeMap<String, HeaderReport> {
        self.reports
            .iter()
            .filter_map(|(key, cell)| Some((key.clone(), cell.lock().ok()?.clone()?)))
            .collect()
    }
    pub fn view(&self) -> Value {
        json!({
            "detected": self.detected(),
            "settings": self.settings,
            "max_headers": MAX_HEADERS,
            "max_leds": MAX_LEDS,
            "max_parts": MAX_PARTS,
            "fan_presets": FAN_PRESETS,
            "vendor_software": self.vendor_software,
            "error": self.error,
        })
    }
    /// Saves the settings; `true` if the controllers have to be opened again.
    pub fn save(&mut self, settings: Settings) -> Result<bool, String> {
        let rewired = self.settings.rewires(&settings);
        self.store(settings)?;
        self.test = None;
        self.light = None;
        Ok(rewired)
    }
    fn store(&mut self, settings: Settings) -> Result<(), String> {
        settings.validate()?;
        if let Some(path) = &self.path {
            let bytes = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let temporary = path.with_extension("json.tmp");
            std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
            std::fs::rename(&temporary, path).map_err(|e| e.to_string())?;
        }
        self.settings = settings;
        self.error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole() -> (Region, Orientation) {
        (Region::FULL, Orientation::default())
    }

    #[test]
    fn defaults_enable_management_and_settings_round_trip() {
        let dir = std::env::temp_dir().join(format!("freergb-mbrgb-{}", std::process::id()));
        let path = dir.join("mainboard-rgb.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = MainboardRgb::default().with_file(path.clone());
        assert!(store.settings().enabled);
        assert_eq!(store.settings().headers::<4>(0x0b05, 0x19af).0, [0; 4]);
        let mut settings = Settings::default();
        settings.controllers.insert(
            key(0x0b05, 0x19af),
            vec![
                Header {
                    leds: 16,
                    name: Some("Front fans".into()),
                    order: ColorOrder::Grb,
                    fallback: Fallback::Off,
                    ..Default::default()
                },
                Header::default(),
            ],
        );
        store.save(settings.clone()).unwrap();
        let loaded = MainboardRgb::default().with_file(path);
        assert_eq!(loaded.settings(), &settings);
        let (leds, names) = loaded.settings().headers::<2>(0x0b05, 0x19af);
        assert_eq!(leds, [16, 0]);
        assert_eq!(names[0].as_deref(), Some("Front fans"));
        let (orders, fallbacks) = loaded.settings().header_options::<2>(0x0b05, 0x19af);
        assert_eq!(orders, [ColorOrder::Grb, ColorOrder::Rgb]);
        assert_eq!(fallbacks, [Fallback::Off, Fallback::Spectrum]);
        let old: Header = serde_json::from_str(r#"{"leds":8}"#).unwrap();
        assert_eq!(
            (old.order, old.fallback),
            (ColorOrder::Rgb, Fallback::Spectrum)
        );
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixed_msi_zones_and_sparse_fusion_slots_keep_their_identity() {
        use freergb_core::LedLayout;
        let mut layout = LedLayout::strip(4);
        for (led, name) in layout.leds.iter_mut().zip([
            "JRGB1 LED",
            "JRAINBOW1 LED",
            "Onboard LEDs LED 1",
            "Onboard LEDs LED 2",
        ]) {
            led.name = name.into();
        }
        assert_eq!(
            fixed_headers(&layout),
            vec![
                json!({"name":"JRGB1","leds":1,"type":"rgb"}),
                json!({"name":"JRAINBOW1","leds":1,"type":"argb"})
            ]
        );
        let mut layout = LedLayout::strip(2);
        layout.leds[0].name = "D_LED2 LED 1".into();
        layout.leds[1].name = "Onboard channel 2 LED 1".into();
        let mut headers = vec![Header::default(); 6];
        headers[1].leds = 1;
        headers[5].leds = 1;
        let ranges = header_ranges("048d:5711", &layout, &headers);
        assert_eq!(ranges[1], Some((0, 1)));
        assert_eq!(ranges[5], Some((1, 1)));
        assert_eq!(zone_label("Front LED fans LED 2"), "Front LED fans");
    }

    #[test]
    fn six_slots_are_reserved_for_it5711_and_mapping_is_validated() {
        let mut s = Settings::default();
        s.controllers
            .insert("048d:5711".into(), vec![Header::default(); 6]);
        assert!(s.validate().is_ok());
        s.controllers
            .get_mut("048d:5711")
            .unwrap()
            .push(Header::default());
        assert!(s.validate().is_err());
        s.controllers.clear();
        s.controllers
            .insert("0b05:19af".into(), vec![Header::default(); 5]);
        assert!(s.validate().is_err());
        let header = Header {
            leds: 2,
            kind: HeaderType::Rgb,
            ..Default::default()
        };
        s.controllers.insert("0b05:19af".into(), vec![header]);
        assert!(s.validate().is_err());
        let h = &mut s.controllers.get_mut("0b05:19af").unwrap()[0];
        h.leds = 1;
        h.region = Some(freergb_core::Region {
            w: 0.0,
            ..Default::default()
        });
        assert!(s.validate().is_err());
    }

    #[test]
    fn balance_changes_what_is_sent_to_its_header_only() {
        use freergb_core::{Frame, LedLayout, Rgb};
        let mut layout = LedLayout::strip(4);
        let names = ["12V RGB header 1", "Front LED 1", "Front LED 2", "PCH"];
        for (led, name) in layout.leds.iter_mut().zip(names) {
            led.name = name.into();
        }
        let mut board = MainboardRgb::default();
        let mut settings = Settings::default();
        settings.controllers.insert(
            "26ce:01a2".into(),
            vec![Header {
                leds: 2,
                name: Some("Front".into()),
                order: ColorOrder::Grb,
                balance: Balance {
                    red: 20.0,
                    green: 50.0,
                    blue: 100.0,
                    ..Balance::default()
                },
                ..Header::default()
            }],
        );
        board.save(settings).unwrap();
        let mut frame = Frame::solid(4, Rgb::new(100, 100, 200));
        let same = |_, _, _| None;
        board.apply("26ce:01a2", &layout, whole(), same, &mut frame);
        assert_eq!(frame.colors()[1], Rgb::new(100, 100, 200));
        let before = frame.clone();
        board.balance("26ce:01a2", &layout, Balance::default(), &mut frame);
        // Green comes first on this strip.
        let sent = Rgb::new(50, 20, 200);
        let plain = Rgb::new(100, 100, 200);
        assert_eq!(frame.colors(), &[plain, sent, sent, plain]);
        // The balance of the board is for the LEDs on no header.
        let less_red = Balance {
            red: 50.0,
            ..Balance::default()
        };
        let mut frame = before;
        board.balance("26ce:01a2", &layout, less_red, &mut frame);
        let plain = Rgb::new(50, 100, 200);
        assert_eq!(frame.colors(), &[plain, sent, sent, plain]);
    }

    #[test]
    fn balance_scales_only_its_header_and_needs_no_reopening() {
        let with = |balance| {
            let header = Header {
                leds: 1,
                balance,
                ..Header::default()
            };
            Settings {
                enabled: true,
                controllers: [(
                    key(0x0b05, 0x19af),
                    vec![
                        Header {
                            leds: 1,
                            ..Header::default()
                        },
                        header,
                    ],
                )]
                .into(),
            }
        };
        let half = Balance {
            red: 70.0,
            green: 50.0,
            blue: 100.0,
            ..Balance::default()
        };
        assert!(!with(Balance::default()).rewires(&with(half)));
        assert!(with(half).validate().is_ok());
        assert!(with(Balance { red: 101.0, ..half }).validate().is_err());
        let stored = serde_json::to_string(&with(Balance::default())).unwrap();
        assert!(
            !stored.contains("balance"),
            "older versions refuse unknown fields"
        );
        let rgb = freergb_core::Rgb::new;
        assert_eq!(half.apply(rgb(100, 200, 200)), rgb(70, 100, 200));
        assert_eq!(
            half.apply(rgb(200, 0, 0)),
            rgb(200, 0, 0),
            "pure stays pure"
        );
        assert_eq!(half.apply(rgb(100, 200, 0)), rgb(140, 200, 0));
        assert_eq!(half.apply(rgb(0, 0, 0)), rgb(0, 0, 0));
        let no_red = Balance { red: 0.0, ..half };
        assert_eq!(no_red.apply(rgb(68, 0, 185)), rgb(0, 0, 185));
        assert_eq!(no_red.apply(rgb(200, 0, 0)), rgb(200, 0, 0));
        let dim = Balance {
            brightness: 50.0,
            ..no_red
        };
        assert_eq!(dim.apply(rgb(68, 0, 184)), rgb(0, 0, 92));
        assert_eq!(dim.apply(rgb(200, 0, 0)), rgb(100, 0, 0));
        assert!(with(Balance {
            brightness: -1.0,
            ..half
        })
        .validate()
        .is_err());
        // Settings of the version before had no brightness.
        let old = r#"{"red": 2.77, "green": 2.77, "blue": 100}"#;
        let old: Balance = serde_json::from_str(old).unwrap();
        assert_eq!(old.brightness, 100.0);
        for v in [rgb(1, 2, 3), rgb(255, 254, 253)] {
            assert_eq!(Balance::default().apply(v), v);
        }
    }

    #[test]
    fn header_mapping_order_and_timed_pattern_use_only_the_selected_zone() {
        use freergb_core::{Canvas, Frame, LedLayout, Region, Rgb};
        let mut board = MainboardRgb::default();
        let mut layout = LedLayout::strip(4);
        for (led, name) in
            layout
                .leds
                .iter_mut()
                .zip(["12V RGB header 1", "Front LED 1", "Front LED 2", "PCH"])
        {
            led.name = name.into();
        }
        let mut settings = Settings::default();
        settings.controllers.insert(
            "26ce:01a2".into(),
            vec![Header {
                leds: 2,
                name: Some("Front".into()),
                order: ColorOrder::Grb,
                region: Some(Region {
                    x: 0.5,
                    w: 0.5,
                    ..Default::default()
                }),
                ..Default::default()
            }],
        );
        board.save(settings).unwrap();
        let mut canvas = Canvas::new(4, 1);
        canvas.paint(|x, _| if x < 0.5 { Rgb::BLUE } else { Rgb::RED });
        let sample = |_, x, y| Some(canvas.sample(x, y));
        let mut frame = Frame::solid(4, Rgb::BLUE);
        board.apply("26ce:01a2", &layout, whole(), sample, &mut frame);
        assert_eq!(
            frame.colors(),
            &[Rgb::BLUE, Rgb::GREEN, Rgb::GREEN, Rgb::BLUE]
        );
        board.start_test("26ce:01a2".into(), 0).unwrap();
        board.test.as_mut().unwrap().2 =
            std::time::Instant::now() - std::time::Duration::from_secs(2);
        board.apply("26ce:01a2", &layout, whole(), sample, &mut frame);
        assert_eq!(frame.colors()[1], Rgb::RED); // green test phase after GRB
        board.test.as_mut().unwrap().2 =
            std::time::Instant::now() - std::time::Duration::from_secs(7);
        board.apply("26ce:01a2", &layout, whole(), sample, &mut frame);
        assert_eq!(frame.colors()[1], Rgb::GREEN); // canvas restored
        board.set_vendor_software(vec!["MSI Center"]);
        assert!(board.start_test("26ce:01a2".into(), 0).is_err());
        assert!(device_key("hid:0b05:19af:serial").is_some());
        assert!(device_key("module:msi-motherboard:1462:7b12:hash").is_some());
        assert!(device_key("hid:0b05:193b:mouse").is_none());
        assert!(device_key("module:msi-keyboard:1462:1234:hash").is_none());
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let mut store = MainboardRgb::default();
        for (key, headers) in [
            ("0b05-19af", vec![Header::default()]),
            ("0B05:19AF", vec![Header::default()]),
            (
                "0b05:19af",
                vec![Header {
                    leds: 513,
                    name: None,
                    ..Default::default()
                }],
            ),
            ("0b05:19af", vec![Header::default(); 5]),
            (
                "0b05:19af",
                vec![Header {
                    leds: 1,
                    name: Some(" ".into()),
                    ..Default::default()
                }],
            ),
            (
                "0b05:19af",
                vec![Header {
                    leds: 1,
                    name: Some("x\n".into()),
                    ..Default::default()
                }],
            ),
        ] {
            let mut settings = Settings::default();
            settings.controllers.insert(key.into(), headers);
            assert!(store.save(settings).is_err(), "{key}");
        }
        assert!(store.settings().controllers.is_empty());
    }

    fn part(kind: PartKind, name: &str, leds: u16, x: f32) -> Part {
        Part {
            kind,
            name: name.into(),
            leds,
            region: Region {
                x,
                y: 0.0,
                w: 0.25,
                h: 1.0,
            },
            orientation: Orientation::default(),
        }
    }

    /// An ASUS board: one onboard LED, then a header with two fans, a strip
    /// of one LED, and one spare LED.
    fn board() -> (MainboardRgb, freergb_core::LedLayout) {
        let mut layout = freergb_core::LedLayout::strip(11);
        for (i, led) in layout.leds.iter_mut().enumerate() {
            led.name = match i {
                0 => "Onboard RGB 1".into(),
                _ => format!("5V ARGB header 1 LED {i}"),
            };
        }
        let mut board = MainboardRgb::default();
        *board.report_cell(0x0b05, 0x19af).lock().unwrap() = Some(HeaderReport {
            fixed_leds: 1,
            headers: vec![freergb_protocols::mainboard_headers::DetectedHeader {
                present: true,
                start: Some(1),
                count: 10,
                ..Default::default()
            }],
        });
        let mut settings = Settings::default();
        settings.controllers.insert(
            "0b05:19af".into(),
            vec![Header {
                leds: 10,
                parts: vec![
                    part(PartKind::Fan, "Fan 1", 4, 0.75),
                    part(PartKind::Fan, "Fan 2", 4, 0.0),
                    part(PartKind::Strip, "Strip", 1, 0.5),
                ],
                ..Default::default()
            }],
        );
        assert_eq!(board.save(settings), Ok(true));
        (board, layout)
    }

    #[test]
    fn each_part_takes_its_colours_from_its_own_place() {
        use freergb_core::{Canvas, Frame, Rgb};
        let (mut board, layout) = board();
        let mut canvas = Canvas::new(8, 8);
        canvas.paint(|x, _| if x < 0.5 { Rgb::BLUE } else { Rgb::RED });
        let show = |board: &MainboardRgb| {
            let mut frame = Frame::solid(11, Rgb::WHITE);
            let sample = |_, x, y| Some(canvas.sample(x, y));
            board.apply("0b05:19af", &layout, whole(), sample, &mut frame);
            frame.colors().to_vec()
        };
        let colors = show(&board);
        assert_eq!(colors[0], Rgb::RED, "the board has a place of its own");
        assert_eq!(colors[1..5], [Rgb::RED; 4]);
        assert_eq!(colors[5..9], [Rgb::BLUE; 4]);
        assert_eq!(colors[9..], [Rgb::RED, Rgb::BLACK], "one LED is spare");

        // Colours from another program stay as they are.
        let mut frame = Frame::solid(11, Rgb::WHITE);
        board.apply("0b05:19af", &layout, whole(), |_, _, _| None, &mut frame);
        assert_eq!(frame.colors(), [Rgb::WHITE; 11]);

        let region = Region {
            x: 0.1,
            w: 0.2,
            ..Region::FULL
        };
        board.place("0b05:19af", 0, 0, Some(region), None).unwrap();
        assert_eq!(show(&board)[1..5], [Rgb::BLUE; 4]);
        assert!(board.place("0b05:19af", 0, 3, Some(region), None).is_err());
    }

    #[test]
    fn the_lights_of_the_board_can_be_placed_lit_and_matched() {
        use freergb_core::{Canvas, Frame, Rgb};
        let (mut board, layout) = board();
        let key = "0b05:19af";
        let own = board.onboard(key, &layout, Region::FULL).unwrap();
        assert_eq!(own.leds, [0]);
        assert!(own.region.w < 1.0);
        assert_eq!(board.onboard("0b05:1939", &layout, Region::FULL), None);

        let mut canvas = Canvas::new(8, 8);
        canvas.paint(|x, _| if x < 0.5 { Rgb::BLUE } else { Rgb::RED });
        let show = |board: &MainboardRgb, region| {
            let mut frame = Frame::solid(11, Rgb::WHITE);
            let sample = |_, x, y| Some(canvas.sample(x, y));
            let place = (region, Orientation::default());
            board.apply(key, &layout, place, sample, &mut frame);
            frame.colors().to_vec()
        };
        let left = Region {
            w: 0.2,
            ..Region::FULL
        };
        assert_eq!(show(&board, left)[0], Rgb::BLUE);
        assert_eq!(show(&board, left)[1..5], [Rgb::RED; 4]);

        board.light_onboard(key.into()).unwrap();
        let lit = show(&board, left);
        assert_eq!(lit[0], Rgb::WHITE);
        assert_eq!(lit[1], Rgb::RED.scaled(CORNER_REST));
        board.light(key.into(), 0, 0, 0).unwrap();
        assert_eq!(show(&board, left)[0], Rgb::BLUE);

        let no_red = Balance {
            red: 0.0,
            ..Balance::default()
        };
        let mut frame = Frame::solid(11, Rgb::new(9, 9, 9));
        board.balance(key, &layout, no_red, &mut frame);
        assert_eq!(frame.colors()[0], Rgb::new(0, 9, 9));
        assert_eq!(frame.colors()[1..], [Rgb::new(9, 9, 9); 10]);
        board.fill_headers(key, &layout, &mut frame, Rgb::BLACK);
        assert_eq!(frame.colors()[0], Rgb::new(0, 9, 9));
        assert_eq!(frame.colors()[1..], [Rgb::BLACK; 10]);
    }

    #[test]
    fn a_ring_runs_clockwise_from_the_top_and_turns_with_the_part() {
        let mut fan = part(PartKind::Fan, "Fan", 4, 0.0);
        fan.region = Region::FULL;
        let near = |a: (f32, f32), b: (f32, f32)| {
            assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-5, "{a:?} {b:?}");
        };
        near(fan.position(0), (0.5, 0.08));
        near(fan.position(1), (0.92, 0.5));
        fan.orientation = serde_json::from_str(r#"{"rotation":90}"#).unwrap();
        near(fan.position(0), (0.92, 0.5));
        let mut strip = part(PartKind::Strip, "Strip", 2, 0.5);
        near(strip.position(0), (0.5 + 0.25 * 0.25, 0.5));
        strip.orientation.flip_x = true;
        near(strip.position(0), (0.5 + 0.25 * 0.75, 0.5));
    }

    #[test]
    fn parts_follow_each_other_on_the_data_line() {
        let (board, layout) = board();
        let parts = board.parts("0b05:19af", &layout);
        let starts: Vec<_> = parts.iter().map(|p| (p.part, p.start)).collect();
        assert_eq!(starts, [(0, 1), (1, 5), (2, 9)]);
        assert!(board.parts("26ce:01a2", &layout).is_empty());
    }

    #[test]
    fn a_part_shows_its_corner_and_follows_a_turn() {
        use freergb_core::{Frame, Rgb};
        let (mut board, layout) = board();
        let key = "0b05:19af";
        let part = |leds| Part {
            kind: PartKind::Strip,
            name: "Strip".into(),
            leds,
            region: Region::FULL,
            orientation: Orientation::default(),
        };
        let mut settings = board.settings.clone();
        let header = &mut settings.controllers.get_mut(key).unwrap()[0];
        header.parts = vec![part(6), part(4)];
        board.save(settings).unwrap();
        let show = |board: &MainboardRgb| {
            let mut frame = Frame::solid(11, Rgb::BLACK);
            let blue = |_: usize, _: f32, _: f32| Some(Rgb::BLUE);
            board.apply(key, &layout, whole(), blue, &mut frame);
            frame.colors()[1..].to_vec()
        };
        assert!(board.light_corner(key.into(), 0, 2).is_err());
        board.light_corner(key.into(), 0, 1).unwrap();
        let mut expected = [Rgb::BLUE.scaled(CORNER_REST); 10];
        expected[6..].copy_from_slice(&[Rgb::BLACK, Rgb::BLACK, Rgb::GREEN, Rgb::WHITE]);
        assert_eq!(show(&board), expected);
        let half = serde_json::from_str(r#"{"rotation":180}"#).unwrap();
        board.place(key, 0, 1, None, Some(half)).unwrap();
        expected[6..].reverse();
        assert_eq!(show(&board), expected);
        board.light(key.into(), 0, 0, 0).unwrap();
        assert_eq!(show(&board), [Rgb::BLUE; 10]);
    }

    #[test]
    fn lighting_a_run_marks_its_first_and_last_led_only_for_a_while() {
        use freergb_core::{Frame, Rgb};
        let (mut board, layout) = board();
        let key = || "0b05:19af".to_owned();
        assert!(board.light(key(), 0, 8, 3).is_err(), "past the header");
        assert!(board.light(key(), 1, 0, 1).is_err(), "no such header");
        board.light(key(), 0, 4, 3).unwrap();
        let show = |board: &MainboardRgb| {
            let mut frame = Frame::solid(11, Rgb::BLUE);
            board.apply("0b05:19af", &layout, whole(), |_, _, _| None, &mut frame);
            frame.colors()[1..].to_vec()
        };
        let mut expected = [Rgb::BLACK; 10];
        expected[4..7].copy_from_slice(&[Rgb::GREEN, Rgb::WHITE, Rgb::RED]);
        assert_eq!(show(&board), expected);
        board.light.as_mut().unwrap().since = Instant::now() - LIGHT_TIME;
        assert_eq!(show(&board), [Rgb::BLUE; 10]);
        board.light(key(), 0, 4, 3).unwrap();
        board.light(key(), 0, 0, 0).unwrap();
        assert_eq!(show(&board), [Rgb::BLUE; 10]);
    }

    #[test]
    fn only_new_wiring_opens_the_controllers_again() {
        let (mut board, _) = board();
        let mut settings = board.settings().clone();
        let header = &mut settings.controllers.get_mut("0b05:19af").unwrap()[0];
        header.parts[0].leds = 6;
        header.parts[1].leds = 2;
        assert_eq!(board.save(settings.clone()), Ok(false));
        settings.controllers.get_mut("0b05:19af").unwrap()[0].leds = 12;
        assert_eq!(board.save(settings), Ok(true));
    }

    #[test]
    fn named_layouts_bring_the_parts_back() {
        let (mut board, _) = board();
        let headers = board.settings().controllers.clone();
        let before: BTreeMap<_, _> = (headers["0b05:19af"][0].parts.iter().enumerate())
            .map(|(p, part)| {
                let place = Place {
                    region: part.region,
                    orientation: part.orientation,
                };
                (format!("0b05:19af/0/{p}"), place)
            })
            .collect();
        board
            .place("0b05:19af", 0, 1, Some(Region::FULL), None)
            .unwrap();
        assert_ne!(board.settings().controllers, headers);
        board.set_places(&before).unwrap();
        assert_eq!(board.settings().controllers, headers);
        // A layout from before there were parts leaves them alone.
        board.set_places(&BTreeMap::new()).unwrap();
        assert_eq!(board.settings().controllers, headers);
    }

    #[test]
    fn parts_must_fit_their_header() {
        let (board, _) = board();
        let check = |change: fn(&mut Header)| {
            let mut settings = board.settings().clone();
            change(&mut settings.controllers.get_mut("0b05:19af").unwrap()[0]);
            settings.validate()
        };
        assert!(check(|_| ()).is_ok());
        assert!(check(|h| h.leds = 8).is_err());
        assert!(check(|h| h.parts[0].leds = 0).is_err());
        assert!(check(|h| h.parts[0].name = " ".into()).is_err());
        assert!(check(|h| h.parts[0].region.w = 0.0).is_err());
        assert!(check(|h| h.parts = vec![h.parts[0].clone(); MAX_PARTS + 1]).is_err());
        assert!(check(|h| {
            h.kind = HeaderType::Rgb;
            h.leds = 1;
        })
        .is_err());
    }
}
