//! Geometry of the preview stage: draws each device by kind and LED count as
//! pixels on one common grid, packs the devices into rows and colours them from an effect canvas.

use crate::matrix;
use crate::targets::{Own, Span};
use freergb_core::{Canvas, Orientation, Region, Rgb};
use freergb_effects::EffectSpec;
use slint::Image;

/// Where an LED is on its device, in pixels of the drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One pixel of a drawn device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixel {
    None,
    /// Housing.
    Body,
    /// Raised parts: the hub of a fan, the frame of a mouse wheel.
    Hub,
    /// Sunken or soft areas: the inside of a fan, the cloth of a mouse mat.
    Well,
    /// Part of the drawn LED with this number.
    Led(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// `w` x `h` pixels, row by row.
    pub pixels: Vec<Pixel>,
    pub leds: Vec<Shape>,
    /// Which LED of the real device each drawn one stands for.
    pub real: Vec<usize>,
    pub region: Region,
    pub orientation: Orientation,
    pub brightness: f32,
    pub online: bool,
    /// Width for the name, so that it does not run into that of a neighbour.
    pub label: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub devices: Vec<Device>,
    pub w: f32,
    pub h: f32,
}

/// LEDs of one drawn fan.
pub const FAN_LEDS: usize = 20;
const GAP: f32 = 6.0;
/// Between rows, with room for the names.
const ROW_GAP: f32 = 10.0;
const MIN_HEIGHT: f32 = 34.0;

/// A device as pixel art. One pixel is a third of a key, about 6 mm, for every
/// device, so their sizes relate to each other.
struct Drawing {
    w: usize,
    h: usize,
    pixels: Vec<Pixel>,
    leds: Vec<Shape>,
}

impl Drawing {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            pixels: vec![Pixel::None; w * h],
            leds: Vec::new(),
        }
    }

    /// `#` body, `+` hub, `-` well, letters are LEDs, anything else is empty.
    fn art(rows: &[&str]) -> Self {
        let mut d = Self::new(rows[0].len(), rows.len());
        for (pixel, c) in d.pixels.iter_mut().zip(rows.concat().bytes()) {
            *pixel = match c {
                b'#' => Pixel::Body,
                b'+' => Pixel::Hub,
                b'-' => Pixel::Well,
                b'a'..=b'z' => Pixel::Led(c - b'a'),
                _ => Pixel::None,
            };
        }
        d
    }

    fn set(&mut self, x: usize, y: usize, pixel: Pixel) {
        if x < self.w && y < self.h {
            self.pixels[y * self.w + x] = pixel;
        }
    }

    fn area(&mut self, x: usize, y: usize, w: usize, h: usize, pixel: Pixel) {
        for (row, column) in (y..y + h).flat_map(|r| (x..x + w).map(move |c| (r, c))) {
            self.set(column, row, pixel);
        }
    }

    /// Housing with its four corner pixels cut off.
    fn body(&mut self, x: usize, y: usize, w: usize, h: usize) {
        self.area(x, y, w, h, Pixel::Body);
        for (cx, cy) in [
            (x, y),
            (x + w - 1, y),
            (x, y + h - 1),
            (x + w - 1, y + h - 1),
        ] {
            self.set(cx, cy, Pixel::None);
        }
    }

    /// Fills the pixels whose centres are less than `r` from that of `x`, `y`.
    fn disc(&mut self, x: usize, y: usize, r: f32, pixel: Pixel) {
        for i in 0..self.pixels.len() {
            let (dx, dy) = (i % self.w, i / self.w);
            if (dx as f32 - x as f32).hypot(dy as f32 - y as f32) < r {
                self.pixels[i] = pixel;
            }
        }
    }

    fn led(&mut self, x: usize, y: usize, w: usize, h: usize, number: usize) {
        // No drawing has more than 255 LEDs.
        self.area(x, y, w, h, Pixel::Led(number as u8));
    }

    /// Copies the pixels of another drawing that are not empty.
    fn put(&mut self, other: &Self, x: usize, y: usize) {
        for (i, pixel) in other.pixels.iter().enumerate() {
            if *pixel != Pixel::None {
                self.set(x + i % other.w, y + i / other.w, *pixel);
            }
        }
    }

    /// Finds out where the LEDs are.
    fn finish(mut self) -> Self {
        let mut bounds: Vec<Option<[usize; 4]>> = Vec::new();
        for (i, pixel) in self.pixels.iter().enumerate() {
            let Pixel::Led(number) = pixel else { continue };
            let (x, y, number) = (i % self.w, i / self.w, usize::from(*number));
            bounds.resize(bounds.len().max(number + 1), None);
            let [left, top, right, bottom] = bounds[number].unwrap_or([x, y, x, y]);
            bounds[number] = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
        }
        let shape = |[left, top, right, bottom]: [usize; 4]| Shape {
            x: left as f32,
            y: top as f32,
            w: (right - left + 1) as f32,
            h: (bottom - top + 1) as f32,
        };
        self.leds = bounds.into_iter().flatten().map(shape).collect();
        self
    }
}

/// Pixels from key to key; a key is two of them wide, then follows a gap.
const KEY: usize = 3;

/// A keyboard of the size that its LEDs suggest; the keys are its LEDs.
fn keyboard(count: usize) -> Drawing {
    // Runs of keys: row, first column, widths; columns and widths in keys.
    type Runs = &'static [(usize, f32, &'static [f32])];
    const FUNCTION: Runs = &[
        (0, 0.0, &[1.0]),
        (0, 2.0, &[1.0; 4]),
        (0, 6.5, &[1.0; 4]),
        (0, 11.0, &[1.0; 4]),
        (0, 15.25, &[1.0; 3]),
    ];
    const LETTERS: Runs = &[
        (
            0,
            0.0,
            &[
                1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0,
            ],
        ),
        (
            1,
            0.0,
            &[
                1.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.5,
            ],
        ),
        (
            2,
            0.0,
            &[
                1.75, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.25,
            ],
        ),
        (
            3,
            0.0,
            &[2.25, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.75],
        ),
        (4, 0.0, &[1.25, 1.25, 1.25, 6.25, 1.25, 1.25, 1.25, 1.25]),
    ];
    const ARROWS: Runs = &[
        (0, 15.25, &[1.0; 3]),
        (1, 15.25, &[1.0; 3]),
        (3, 16.25, &[1.0]),
        (4, 15.25, &[1.0; 3]),
    ];
    const NUMBERS: Runs = &[
        (0, 18.5, &[1.0; 4]),
        (1, 18.5, &[1.0; 3]),
        (2, 18.5, &[1.0; 3]),
        (3, 18.5, &[1.0; 3]),
        (4, 18.5, &[2.0, 1.0]),
    ];
    // Boards that only report zones could be any size; most are full size.
    let numbers = !(30..96).contains(&count);
    let arrows = numbers || count >= 75;
    // The function keys stand a little apart.
    let top = if arrows { KEY + 1 } else { 0 };
    let columns = if numbers {
        22.5
    } else if arrows {
        18.25
    } else {
        15.0
    };
    let at = |column: f32| (column * KEY as f32).round() as usize;
    let (w, h) = (at(columns) + 1, top + 5 * KEY + 1);
    let mut d = Drawing::new(w, h);
    d.body(0, 0, w, h);
    let mut number = 0;
    let mut runs = |offset: usize, list: Runs| {
        for (row, column, widths) in list {
            let mut x = *column;
            for width in *widths {
                let (left, right) = (at(x), at(x + width) - 1);
                d.led(1 + left, 1 + offset + row * KEY, right - left, 2, number);
                number += 1;
                x += width;
            }
        }
    };
    if arrows {
        runs(0, FUNCTION);
    }
    runs(top, LETTERS);
    if arrows {
        runs(top, ARROWS);
    }
    if numbers {
        runs(top, NUMBERS);
        for (i, row) in [1, 3].into_iter().enumerate() {
            d.led(1 + at(21.5), 1 + top + row * KEY, 2, KEY + 2, number + i);
        }
    }
    d
}

/// Wheel and logo; more LEDs are the light around the base.
fn mouse(count: usize) -> Drawing {
    let mut rows = [
        "...#####...",
        "..###-###..",
        ".####-####.",
        "####+++####",
        "####+a+####",
        "####+a+####",
        "####+a+####",
        "####+++####",
        "###########",
        "###########",
        "#####b#####",
        "####bbb####",
        "#####b#####",
        "###########",
        "###########",
        "###########",
        ".#########.",
        "..#######..",
        "...#####...",
    ];
    if count > 2 {
        rows[13..].copy_from_slice(&[
            "c#########m",
            "c#########m",
            "d#########l",
            ".e#######k.",
            "..fg###ij..",
            "...ghhhi...",
        ]);
    }
    Drawing::art(&rows)
}

/// A mouse mat: cloth with a lit edge, clockwise from the top left corner.
fn mat() -> Drawing {
    const LONG: usize = 20;
    const SHORT: usize = 15;
    const W: usize = 2 * LONG + 2;
    const H: usize = 2 * SHORT + 2;
    let mut d = Drawing::new(W, H);
    d.body(0, 0, W, H);
    d.area(1, 1, W - 2, H - 2, Pixel::Well);
    for i in 0..LONG {
        d.led(1 + 2 * i, 0, 2, 1, i);
        d.led(W - 3 - 2 * i, H - 1, 2, 1, LONG + SHORT + i);
    }
    for i in 0..SHORT {
        d.led(W - 1, 1 + 2 * i, 1, 2, LONG + i);
        d.led(0, H - 3 - 2 * i, 1, 2, 2 * LONG + SHORT + i);
    }
    d
}

/// Square frames with a ring of light, clockwise from the top.
fn fans(count: usize) -> Drawing {
    const SIZE: usize = 19;
    const MID: usize = SIZE / 2;
    let mut d = Drawing::new(count * (SIZE + 1) - 1, SIZE);
    for fan in 0..count {
        let left = fan * (SIZE + 1);
        d.body(left, 0, SIZE, SIZE);
        d.disc(left + MID, MID, 8.6, Pixel::Well);
        for (x, y) in (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))) {
            let (dx, dy) = (x as f32 - MID as f32, y as f32 - MID as f32);
            if (6.4..8.6).contains(&dx.hypot(dy)) {
                let turn = dx.atan2(-dy) / std::f32::consts::TAU;
                let led = (turn.rem_euclid(1.0) * FAN_LEDS as f32).round() as usize % FAN_LEDS;
                d.led(left + x, y, 1, 1, fan * FAN_LEDS + led);
            }
        }
        d.disc(left + MID, MID, 2.6, Pixel::Hub);
    }
    d
}

fn memory() -> Drawing {
    let mut d = Drawing::new(9, 17);
    for stick in 0..2 {
        d.body(stick * 5, 0, 4, 17);
        for i in 0..8 {
            d.led(stick * 5 + 1, 1 + 2 * i, 2, 1, stick * 8 + i);
        }
    }
    d
}

fn headset() -> Drawing {
    Drawing::art(&[
        ".....#########.....",
        "...####.....####...",
        "..##...........##..",
        ".##.............##.",
        ".#...............#.",
        ".#...............#.",
        ".#...............#.",
        "####...........####",
        "#####.........#####",
        "#aa##.........##dd#",
        "#aa##.........##dd#",
        "#####.........#####",
        "#bb##.........##ee#",
        "#bb##.........##ee#",
        "#####.........#####",
        "#cc##.........##ff#",
        "#cc##.........##ff#",
        "#####.........#####",
        "####...........####",
    ])
}

/// Up to 22 LEDs stand apart, more of them side by side.
fn strip(leds: usize) -> Drawing {
    let count = leds.clamp(1, 66);
    let (step, led) = if count <= 22 { (3, 2) } else { (1, 1) };
    let w = count * step + 2 - (step - led);
    let mut d = Drawing::new(w, 4);
    d.body(0, 0, w, 4);
    for i in 0..count {
        d.led(1 + i * step, 1, led, 2, i);
    }
    d
}

/// A compact board with a touchpad below.
fn laptop() -> Drawing {
    let keys = keyboard(61);
    let (w, h) = (keys.w + 2, keys.h + 15);
    let mut d = Drawing::new(w, h);
    d.body(0, 0, w, h);
    d.put(&keys, 1, 1);
    // The corners of the board are part of the housing here.
    d.area((w - 18) / 2, keys.h + 3, 18, 10, Pixel::Well);
    d
}

fn keypad() -> Drawing {
    let mut d = Drawing::new(5 * KEY + 1, 22);
    d.body(0, 0, 5 * KEY + 1, 22);
    for i in 0..20 {
        d.led(1 + i % 5 * KEY, 1 + i / 5 * KEY, 2, 2, i);
    }
    d.area(2, 14, 12, 6, Pixel::Well);
    d
}

/// A bulb: its light is the one LED.
fn lamp() -> Drawing {
    Drawing::art(&[
        "....###....",
        "..##aaa##..",
        ".#aaaaaaa#.",
        ".#aaaaaaa#.",
        "#aaaaaaaaa#",
        "#aaaaaaaaa#",
        "#aaaaaaaaa#",
        ".#aaaaaaa#.",
        ".#aaaaaaa#.",
        "..#aaaaa#..",
        "...#aaa#...",
        "...#####...",
        "...+++++...",
        "...#####...",
        "...+++++...",
        "....###....",
    ])
}

/// Processor, memory and card slots, lit along both edges.
fn mainboard() -> Drawing {
    const SIDE: usize = 30;
    let mut d = Drawing::new(SIDE, SIDE);
    d.body(0, 0, SIDE, SIDE);
    d.area(7, 4, 8, 8, Pixel::Well);
    d.area(9, 6, 4, 4, Pixel::Hub);
    for i in 0..4 {
        d.area(17 + 2 * i, 3, 1, 11, Pixel::Well);
    }
    for i in 0..3 {
        d.area(6, 17 + 4 * i, 17, 1, Pixel::Well);
    }
    for i in 0..6 {
        d.led(2, 2 + 3 * i, 2, 2, i);
    }
    for i in 0..9 {
        d.led(SIDE - 4, 2 + 3 * i, 2, 2, 6 + i);
    }
    d
}

/// A graphics card seen from its fans, with a lit bar.
fn card() -> Drawing {
    let mut d = Drawing::new(44, 18);
    d.body(0, 0, 44, 18);
    for i in 0..3 {
        d.disc(8 + 14 * i, 10, 6.4, Pixel::Well);
        d.disc(8 + 14 * i, 10, 2.3, Pixel::Hub);
    }
    for i in 0..20 {
        d.led(2 + 2 * i, 1, 2, 1, i);
    }
    d
}

/// A small box with the strip it drives.
fn controller(leds: usize) -> Drawing {
    const BOX: usize = 14;
    let strip = strip(leds);
    let w = strip.w.max(BOX);
    let mut d = Drawing::new(w, 9 + strip.h);
    let x = (w - BOX) / 2;
    d.body(x, 0, BOX, 7);
    for i in 0..4 {
        d.area(x + 2 + 3 * i, 3, 1, 2, Pixel::Well);
    }
    d.area(w / 2 - 1, 7, 2, 2, Pixel::Hub);
    d.put(&strip, (w - strip.w) / 2, 9);
    d
}

/// What a device is drawn as, in the order of the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Look {
    Laptop,
    Keyboard,
    Keypad,
    Mat,
    Mouse,
    Headset,
    Lamp,
    Mainboard,
    Card,
    Fans,
    Cooler,
    Memory,
    Controller,
    Strip,
}

impl Look {
    /// The service has no kind of its own for many devices; for those the name
    /// decides, and what nothing is known about is drawn as a strip.
    fn of(source: &Source) -> Self {
        // Parts of names first, then whole words.
        const NAMES: [(Look, &[&str], &[&str]); 7] = [
            (
                Look::Mat,
                &[
                    "goliathus",
                    "firefly",
                    "strider",
                    "mouse mat",
                    "mousemat",
                    "mouse pad",
                    "mousepad",
                    "balteus",
                    "polaris",
                ],
                &["qck"],
            ),
            (Look::Mainboard, &["motherboard", "mainboard"], &[]),
            (
                Look::Card,
                &["geforce", "radeon", "graphics card"],
                &["gpu", "rtx", "gtx"],
            ),
            (Look::Laptop, &["razer blade"], &["laptop", "notebook"]),
            (Look::Fans, &[], &["fan", "fans"]),
            (Look::Lamp, &[], &["lamp", "bulb"]),
            (
                Look::Controller,
                &[],
                &["controller", "hub", "commander", "node"],
            ),
        ];
        const KEYPADS: [&str; 5] = ["tartarus", "orbweaver", "nostromo", "keypad", "numpad"];
        let name = source.name.to_lowercase();
        let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
        match source.kind.as_str() {
            "Keyboard" if has(&KEYPADS) => Self::Keypad,
            "Keyboard" => Self::Keyboard,
            "Mouse" => Self::Mouse,
            "Headset" => Self::Headset,
            "FanHub" => Self::Fans,
            "Cooler" => Self::Cooler,
            "Memory" => Self::Memory,
            _ => {
                // Strips of these makers have more LEDs than a bulb.
                if source.leds <= 1 && matches!(source.vendor.as_str(), "LIFX" | "Yeelight") {
                    return Self::Lamp;
                }
                let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
                NAMES
                    .iter()
                    .find(|(_, parts, whole)| has(parts) || whole.iter().any(|w| words.contains(w)))
                    .map_or(Self::Strip, |(look, ..)| *look)
            }
        }
    }

    /// Things on the desk, things in the case, strips: each has its own rows.
    fn group(self) -> u8 {
        match self {
            Self::Laptop
            | Self::Keyboard
            | Self::Keypad
            | Self::Mat
            | Self::Mouse
            | Self::Headset
            | Self::Lamp => 0,
            Self::Mainboard | Self::Card | Self::Fans | Self::Cooler | Self::Memory => 1,
            Self::Controller | Self::Strip => 2,
        }
    }
}

/// The name of the icon for a device (`Kinds.icon`). Like the drawing it looks
/// at the product name where the service knows no kind.
pub fn icon_kind(kind: &str, name: &str, vendor: &str) -> String {
    const GAMEPADS: [&str; 4] = ["dualshock", "dualsense", "gamepad", "xbox"];
    let lower = name.to_lowercase();
    if GAMEPADS.iter().any(|part| lower.contains(part)) {
        return "Gamepad".into();
    }
    let source = Source {
        name: name.into(),
        vendor: vendor.into(),
        kind: kind.into(),
        id: String::new(),
        leds: 0,
        places: Vec::new(),
        region: Region::FULL,
        orientation: Orientation::default(),
        brightness: 1.0,
        online: true,
    };
    match Look::of(&source) {
        Look::Laptop => "Laptop",
        Look::Mat => "Mousemat",
        Look::Lamp => "Lamp",
        Look::Mainboard => "Mainboard",
        Look::Card => "GraphicsCard",
        Look::Fans => "FanHub",
        _ => kind,
    }
    .into()
}

fn draw(look: Look, leds: usize) -> Drawing {
    let drawing = match look {
        Look::Laptop => laptop(),
        Look::Keyboard => keyboard(leds),
        Look::Keypad => keypad(),
        Look::Mouse => mouse(leds),
        Look::Mat => mat(),
        Look::Lamp => lamp(),
        Look::Mainboard => mainboard(),
        Look::Card => card(),
        Look::Fans => fans((leds / FAN_LEDS).clamp(1, 4)),
        Look::Cooler => fans(1),
        Look::Memory => memory(),
        Look::Headset => headset(),
        Look::Controller => controller(leds),
        Look::Strip => strip(leds),
    };
    drawing.finish()
}

/// What the scene needs to know about a device from `devices.list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub kind: String,
    pub leds: usize,
    /// Real positions (0..1) of the LEDs, once known.
    pub places: Vec<(f32, f32)>,
    pub region: Region,
    pub orientation: Orientation,
    pub brightness: f32,
    pub online: bool,
}

/// The drawing may show more or fewer LEDs than there are, at other places. On
/// a flat layout such as a keyboard the nearest real LED counts, else the order.
fn real_leds(drawing: &Drawing, source: &Source) -> Vec<usize> {
    let flat = |axis: fn(&(f32, f32)) -> f32| {
        let first = source.places.first().map(axis);
        source.places.iter().any(|p| Some(axis(p)) != first)
    };
    let by_place = flat(|p| p.0) && flat(|p| p.1);
    let drawn = drawing.leds.len().max(1);
    let nearest = |led: &Shape| {
        let (x, y) = (
            (led.x + led.w / 2.0) / drawing.w as f32,
            (led.y + led.h / 2.0) / drawing.h as f32,
        );
        let far = |p: &(f32, f32)| (p.0 - x).powi(2) + (p.1 - y).powi(2);
        let places = source.places.iter().enumerate();
        places
            .min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
            .map_or(0, |(i, _)| i)
    };
    let leds = drawing.leds.iter().enumerate();
    leds.map(|(i, led)| {
        if by_place {
            nearest(led)
        } else {
            i * source.leds / drawn
        }
    })
    .collect()
}

/// Colours the device really shows; `None` if they do not fit its LEDs.
pub fn real_colors(device: &Device, shown: &[Rgb]) -> Option<Vec<Rgb>> {
    let leds = device.real.iter();
    leds.map(|i| shown.get(*i).copied()).collect()
}

/// Packs the devices in rows; tries several row widths and keeps the one that
/// shows them largest on a stage with the given aspect ratio. Desk, case and
/// strips get rows of their own unless that costs too much size.
pub fn arrange(sources: &[Source], aspect: f32) -> Scene {
    let looks: Vec<Look> = sources.iter().map(Look::of).collect();
    let drawings: Vec<_> = sources
        .iter()
        .zip(&looks)
        .map(|(s, look)| draw(*look, s.leds))
        .collect();
    let mut order: Vec<usize> = (0..drawings.len()).collect();
    order.sort_by_key(|i| looks[*i]);
    // One mouse and one mat: the mouse lies on the mat.
    let only = |look: Look| {
        let mut all = (0..looks.len()).filter(|i| looks[*i] == look);
        all.next().filter(|_| all.next().is_none())
    };
    let pair = only(Look::Mat).zip(only(Look::Mouse));
    if let Some((_, mouse)) = pair {
        order.retain(|i| *i != mouse);
    }
    let mut best: Option<(f32, Scene)> = None;
    for (grouped, limit) in [true, false]
        .into_iter()
        .flat_map(|g| (48..=384).step_by(16).map(move |limit| (g, limit)))
    {
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut width = 0.0;
        let mut group = None;
        for &i in &order {
            let d = &drawings[i];
            let other = grouped && group.is_some_and(|g| g != looks[i].group());
            if width > 0.0 && (other || width + GAP + d.w as f32 > limit as f32) {
                rows.push(Vec::new());
                width = 0.0;
            }
            group = Some(looks[i].group());
            width += if width > 0.0 { GAP } else { 0.0 } + d.w as f32;
            rows.last_mut().expect("a row").push(i);
        }
        let row_w = |row: &[usize]| {
            row.iter().map(|i| drawings[*i].w as f32).sum::<f32>()
                + GAP * row.len().saturating_sub(1) as f32
        };
        let w = rows.iter().map(|r| row_w(r)).fold(1.0, f32::max);
        let mut devices = Vec::new();
        let mut place = |i: usize, x: f32, y: f32| {
            let (s, d) = (&sources[i], &drawings[i]);
            devices.push(Device {
                id: s.id.clone(),
                name: s.name.clone(),
                x,
                y,
                w: d.w as f32,
                h: d.h as f32,
                pixels: d.pixels.clone(),
                leds: d.leds.clone(),
                real: real_leds(d, s),
                region: s.region,
                orientation: s.orientation,
                brightness: s.brightness,
                online: s.online,
                label: match pair {
                    Some((mat, mouse)) if mouse == i => drawings[mat].w as f32 - 4.0,
                    _ => d.w as f32 + GAP - 1.0,
                },
            });
        };
        let mut y = 0.0;
        for row in &rows {
            let h = row
                .iter()
                .map(|i| drawings[*i].h as f32)
                .fold(0.0, f32::max);
            // Whole pixels, so that all devices share one grid.
            let mut x = ((w - row_w(row)) / 2.0).floor();
            for i in row {
                let d = &drawings[*i];
                // One ground line per row, so the names line up.
                let top = y + h - d.h as f32;
                place(*i, x, top);
                if let Some((mat, mouse)) = pair.filter(|(mat, _)| mat == i) {
                    let (mat, d) = (&drawings[mat], &drawings[mouse]);
                    // Above the middle: its name is written below it.
                    let (left, down) = ((mat.w - d.w) / 2, (mat.h - d.h) / 3);
                    place(mouse, x + left as f32, top + down as f32);
                }
                x += d.w as f32 + GAP;
            }
            y += h + ROW_GAP;
        }
        // Small setups keep a sensible size instead of filling the stage.
        let h = (y - ROW_GAP).max(MIN_HEIGHT);
        let fit = (aspect / w).min(1.0 / h);
        let scale = if grouped { fit * 1.05 } else { fit };
        if best.as_ref().is_none_or(|(s, _)| scale > *s * 1.001) {
            best = Some((scale, Scene { devices, w, h }));
        }
    }
    let mut scene = best.map(|(_, scene)| scene).unwrap_or_default();
    // Centre vertically when the minimum height added room.
    let used = scene.devices.iter().map(|d| d.y + d.h).fold(0.0, f32::max);
    for device in &mut scene.devices {
        device.y += ((scene.h - used) / 2.0).floor();
    }
    scene
}

/// Colour of each drawn LED of `device`: from its own effects where it has any,
/// else from the main effect on `main`. `find` gives the canvas of an effect.
pub fn colors<'a>(
    device: &Device,
    main: &'a Canvas,
    own: Option<&Own>,
    find: impl Fn(&EffectSpec) -> Option<&'a Canvas>,
    brightness: f32,
) -> Vec<Rgb> {
    let level = (brightness * device.brightness).clamp(0.0, 1.0);
    let place = |led: &Shape| {
        (
            (led.x + led.w / 2.0) / device.w,
            (led.y + led.h / 2.0) / device.h,
        )
    };
    // Canvas, span and the area that an effect with `Span::Target` fills.
    let mut sources = vec![(main, Span::Canvas, Region::FULL); device.leds.len()];
    if let Some(own) = own {
        if let Some(canvas) = own.effect.as_ref().and_then(&find) {
            sources.fill((canvas, own.span, Region::FULL));
        }
        for zone in &own.zones {
            let Some(canvas) = find(&zone.effect) else {
                continue;
            };
            let members: Vec<usize> = (0..device.leds.len())
                .filter(|i| zone.leds.iter().any(|l| usize::from(*l) == device.real[*i]))
                .collect();
            let (mut left, mut top, mut right, mut bottom) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
            for led in members.iter().map(|i| &device.leds[*i]) {
                left = left.min(led.x / device.w);
                top = top.min(led.y / device.h);
                right = right.max((led.x + led.w) / device.w);
                bottom = bottom.max((led.y + led.h) / device.h);
            }
            let area = Region {
                x: left,
                y: top,
                w: right - left,
                h: bottom - top,
            };
            for i in members {
                sources[i] = (canvas, zone.span, area);
            }
        }
    }
    device
        .leds
        .iter()
        .zip(sources)
        .map(|(led, (canvas, span, area))| {
            let (u, v) = place(led);
            let c = match span {
                Span::Target => {
                    let (u, v) = ((u - area.x) / area.w, (v - area.y) / area.h);
                    let (u, v) = device.orientation.apply(u, v);
                    canvas.sample(u, v)
                }
                Span::Canvas => {
                    let (u, v) = device.orientation.apply(u, v);
                    canvas.sample(
                        device.region.x + u * device.region.w,
                        device.region.y + v * device.region.h,
                    )
                }
            };
            let [r, g, b] = c.to_array().map(|x| (f32::from(x) * level) as u8);
            Rgb::new(r, g, b)
        })
        .collect()
}

/// The device with `colors` on its LEDs, `pitch` screen pixels per pixel.
pub fn picture(device: &Device, colors: &[Rgb], pitch: usize) -> Image {
    const BODY: [f32; 3] = [60.0, 60.0, 67.0];
    const HUB: [f32; 3] = [104.0, 104.0, 114.0];
    const WELL: [f32; 3] = [30.0, 30.0, 35.0];
    matrix::picture(device.w as usize, pitch, &device.pixels, |pixel| {
        Some(match pixel {
            Pixel::None => return None,
            Pixel::Body => BODY,
            Pixel::Hub => HUB,
            Pixel::Well => WELL,
            Pixel::Led(i) => {
                matrix::shown(colors.get(usize::from(*i)).copied().unwrap_or_default())
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(kind: &str, leds: usize) -> Source {
        Source {
            id: kind.into(),
            name: kind.into(),
            vendor: String::new(),
            kind: kind.into(),
            leds,
            places: Vec::new(),
            region: Region::FULL,
            orientation: Orientation::default(),
            brightness: 1.0,
            online: true,
        }
    }

    #[test]
    fn devices_never_overlap_and_stay_inside() {
        let sources = [
            source("Keyboard", 104),
            source("Mouse", 3),
            source("FanHub", 60),
            source("Memory", 16),
            source("LightingController", 120),
            source("Other", 1),
        ];
        let scene = arrange(&sources, 2.4);
        assert_eq!(scene.devices.len(), sources.len());
        for (i, a) in scene.devices.iter().enumerate() {
            assert!(a.x >= 0.0 && a.y >= 0.0);
            assert_eq!((a.x.fract(), a.y.fract()), (0.0, 0.0), "off the grid");
            assert!(a.x + a.w <= scene.w + 0.01 && a.y + a.h <= scene.h + 0.01);
            for led in &a.leds {
                assert!(led.x >= 0.0 && led.x + led.w <= a.w + 0.01, "{}", a.id);
                assert!(led.y >= 0.0 && led.y + led.h <= a.h + 0.01, "{}", a.id);
            }
            for b in &scene.devices[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{} overlaps {}", a.id, b.id);
            }
        }
    }

    #[test]
    fn the_drawing_follows_the_device() {
        let keys = |leds| draw(Look::Keyboard, leds);
        assert_eq!(keys(104).leds.len(), 104);
        assert!(keys(104).w > keys(87).w && keys(87).w > keys(61).w);
        assert_eq!(keys(6).w, keys(104).w, "zones say nothing about the size");
        let named = |name: &str, kind: &str| {
            let mut s = source(kind, 48);
            s.name = name.into();
            Look::of(&s)
        };
        assert_eq!(named("Razer Goliathus", "Other"), Look::Mat);
        assert_eq!(named("AURA Fan Hub", "LightingController"), Look::Fans);
        assert_eq!(named("Fantasy strip", "Other"), Look::Strip);
        assert_eq!(named("Firefly", "Mouse"), Look::Mouse);
        let board = "ASUS Aura motherboard RGB/ARGB";
        assert_eq!(named(board, "LightingController"), Look::Mainboard);
        assert_eq!(named("KFA2 GeForce RTX 4070", "Other"), Look::Card);
        assert_eq!(named("NZXT RGB Controller", "Other"), Look::Controller);
        assert_eq!(named("Razer Blade 15 (2022)", "Other"), Look::Laptop);
        assert_eq!(named("Razer Tartarus V2", "Keyboard"), Look::Keypad);
        assert_eq!(named("Something new", "Other"), Look::Strip);
        let mut light = source("LightingController", 1);
        light.vendor = "LIFX".into();
        assert_eq!(Look::of(&light), Look::Lamp);
    }

    #[test]
    fn every_drawing_is_complete() {
        use Look::*;
        for look in [
            Laptop, Keyboard, Keypad, Mat, Mouse, Headset, Lamp, Mainboard, Card, Fans, Cooler,
            Memory, Controller, Strip,
        ] {
            for leds in [1, 3, 20, 61, 87, 104, 300] {
                let d = draw(look, leds);
                assert!(!d.leds.is_empty());
                assert_eq!(d.pixels.len(), d.w * d.h, "{look:?} {leds}");
                // Every LED has pixels of its own, so the numbers have no gaps.
                let last = d.pixels.iter().filter_map(|p| match p {
                    Pixel::Led(i) => Some(usize::from(*i)),
                    _ => None,
                });
                assert_eq!(last.max(), Some(d.leds.len() - 1), "{look:?} {leds}");
            }
        }
    }

    #[test]
    fn a_single_mouse_lies_on_the_only_mat() {
        let mut mat = source("Other", 1);
        mat.name = "Razer Goliathus".into();
        let sources = [source("Mouse", 2), source("Keyboard", 104), mat];
        let scene = arrange(&sources, 2.4);
        let names: Vec<&str> = scene.devices.iter().map(|d| d.name.as_str()).collect();
        // The mouse comes after the mat, so it is drawn and clicked on top.
        assert_eq!(names, ["Keyboard", "Razer Goliathus", "Mouse"]);
        let (mat, mouse) = (&scene.devices[1], &scene.devices[2]);
        assert!(mouse.x > mat.x && mouse.x + mouse.w < mat.x + mat.w);
        assert!(mouse.y > mat.y && mouse.y + mouse.h < mat.y + mat.h);
    }

    #[test]
    fn no_devices_give_an_empty_scene() {
        assert!(arrange(&[], 2.4).devices.is_empty());
    }

    #[test]
    fn brightness_scales_led_colours() {
        let mut canvas = Canvas::new(8, 8);
        canvas.fill(Rgb::new(200, 100, 0));
        let scene = arrange(&[source("Mouse", 2)], 2.4);
        let c = colors(&scene.devices[0], &canvas, None, |_| None, 0.5);
        assert_eq!(c[0], Rgb::new(100, 50, 0));
    }

    #[test]
    fn a_zone_shows_its_own_effect_on_its_leds_only() {
        let (mut main, mut other) = (Canvas::new(8, 8), Canvas::new(8, 8));
        main.fill(Rgb::GREEN);
        other.fill(Rgb::RED);
        let effect = EffectSpec::default_for("solid").unwrap();
        let own = Own {
            zones: vec![crate::targets::Zone {
                name: "Fan 2".into(),
                leds: (20..40).collect(),
                effect,
                span: Span::Target,
            }],
            ..Own::default()
        };
        let scene = arrange(&[source("FanHub", 60)], 2.4);
        let c = colors(&scene.devices[0], &main, Some(&own), |_| Some(&other), 1.0);
        assert!(c[..20].iter().all(|c| *c == Rgb::GREEN));
        assert!(c[20..40].iter().all(|c| *c == Rgb::RED));
        assert!(c[40..].iter().all(|c| *c == Rgb::GREEN));
    }

    #[test]
    fn drawn_leds_show_the_nearest_real_one_or_follow_the_order() {
        let mut strip = source("LightingController", 4);
        strip.places = vec![(0.1, 0.5), (0.4, 0.5), (0.6, 0.5), (0.9, 0.5)];
        let mut board = source("Keyboard", 4);
        // Real order is not the drawn order: bottom row first.
        board.places = vec![(0.2, 0.9), (0.8, 0.9), (0.2, 0.1), (0.8, 0.1)];
        let scene = arrange(&[strip, board], 2.4);
        assert_eq!(scene.devices[1].real, [0, 1, 2, 3], "strips come last");
        let keys = &scene.devices[0].real;
        assert_eq!((keys[0], keys[15]), (2, 3), "Escape and the last top key");
        let shown = [Rgb::RED, Rgb::RED, Rgb::GREEN, Rgb::RED];
        let c = real_colors(&scene.devices[0], &shown).unwrap();
        assert_eq!((c[0], c[15]), (Rgb::GREEN, Rgb::RED));
        assert_eq!(real_colors(&scene.devices[0], &shown[..2]), None);
    }
}
