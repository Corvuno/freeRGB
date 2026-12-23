//! Geometry of the preview stage: draws each device by kind and LED count,
//! packs the devices into rows and colours them from an effect canvas.

use crate::targets::{Own, Span};
use freergb_core::{Canvas, Orientation, Region, Rgb};
use freergb_effects::EffectSpec;
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// The flat shapes that devices are made of; the page has one look for each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    /// Housing: a plain rounded area.
    Body,
    /// Hub of a fan, slot of a mouse wheel.
    Hub,
    /// Headband of a headset: the upper half of a ring.
    Band,
    /// Sunken or soft area: the inside of a fan, the cloth of a mouse mat.
    Well,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub bodies: Vec<(Part, Shape)>,
    pub leds: Vec<Shape>,
    /// Which LED of the real device each drawn one stands for.
    pub real: Vec<usize>,
    pub region: Region,
    pub orientation: Orientation,
    pub brightness: f32,
    pub online: bool,
    /// Lies on a mouse mat, which is dark in both themes.
    pub on_mat: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub devices: Vec<Device>,
    pub w: f32,
    pub h: f32,
}

/// Drawn LEDs per device; longer devices are shown with fewer, wider LEDs.
const MAX_LEDS: usize = 120;
/// LEDs of one drawn fan.
pub const FAN_LEDS: usize = 20;
const GAP: f32 = 40.0;
/// Between rows, with room for the names.
const ROW_GAP: f32 = 64.0;
const MIN_HEIGHT: f32 = 210.0;

fn shape(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape { x, y, w, h, r }
}

struct Drawing {
    w: f32,
    h: f32,
    bodies: Vec<(Part, Shape)>,
    leds: Vec<Shape>,
}

/// Everything is drawn in millimetres, so the devices relate to each other.
const KEY: f32 = 19.0;

/// A keyboard of the size that its LEDs suggest; the keys are its LEDs.
fn keyboard(count: usize) -> Drawing {
    // Runs of keys: row, first column, widths; all in key widths.
    const FUNCTION: &[(f32, f32, &[f32])] = &[
        (0.0, 0.0, &[1.0]),
        (0.0, 2.0, &[1.0; 4]),
        (0.0, 6.5, &[1.0; 4]),
        (0.0, 11.0, &[1.0; 4]),
    ];
    const LETTERS: &[(f32, f32, &[f32])] = &[
        (
            0.0,
            0.0,
            &[
                1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0,
            ],
        ),
        (
            1.0,
            0.0,
            &[
                1.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.5,
            ],
        ),
        (
            2.0,
            0.0,
            &[
                1.75, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.25,
            ],
        ),
        (
            3.0,
            0.0,
            &[2.25, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.75],
        ),
        (4.0, 0.0, &[1.25, 1.25, 1.25, 6.25, 1.25, 1.25, 1.25, 1.25]),
    ];
    const ARROWS: &[(f32, f32, &[f32])] = &[
        (0.0, 15.25, &[1.0; 3]),
        (1.0, 15.25, &[1.0; 3]),
        (3.0, 16.25, &[1.0]),
        (4.0, 15.25, &[1.0; 3]),
    ];
    const NUMBERS: &[(f32, f32, &[f32])] = &[
        (0.0, 18.5, &[1.0; 4]),
        (1.0, 18.5, &[1.0; 3]),
        (2.0, 18.5, &[1.0; 3]),
        (3.0, 18.5, &[1.0; 3]),
        (4.0, 18.5, &[2.0, 1.0]),
    ];
    const EDGE: f32 = 7.0;
    const SPACE: f32 = 3.5;
    // Boards that only report zones could be any size; most are full size.
    let numbers = !(30..96).contains(&count);
    let arrows = numbers || count >= 75;
    let top = if arrows { 1.25 } else { 0.0 };
    let columns = if numbers {
        22.5
    } else if arrows {
        18.25
    } else {
        15.0
    };
    let mut leds = Vec::new();
    let mut key = |row: f32, column: f32, w: f32, h: f32| {
        leds.push(shape(
            EDGE + column * KEY + SPACE / 2.0,
            EDGE + row * KEY + SPACE / 2.0,
            w * KEY - SPACE,
            h * KEY - SPACE,
            3.5,
        ));
    };
    let mut runs = |offset: f32, list: &[(f32, f32, &[f32])]| {
        for (row, column, widths) in list {
            let mut x = *column;
            for w in *widths {
                key(offset + row, x, *w, 1.0);
                x += w;
            }
        }
    };
    if arrows {
        runs(0.0, FUNCTION);
        runs(0.0, &[(0.0, 15.25, &[1.0; 3])]);
    }
    runs(top, LETTERS);
    if arrows {
        runs(top, ARROWS);
    }
    if numbers {
        runs(top, NUMBERS);
        key(top + 1.0, 21.5, 1.0, 2.0);
        key(top + 3.0, 21.5, 1.0, 2.0);
    }
    let (w, h) = (columns * KEY + 2.0 * EDGE, (top + 5.0) * KEY + 2.0 * EDGE);
    Drawing {
        w,
        h,
        bodies: vec![(Part::Body, shape(0.0, 0.0, w, h, 10.0))],
        leds,
    }
}

/// Wheel and logo; more LEDs are the light around the base.
fn mouse(count: usize) -> Drawing {
    const W: f32 = 66.0;
    const H: f32 = 120.0;
    let mut leds = vec![
        shape(W / 2.0 - 3.5, 21.0, 7.0, 20.0, 3.5),
        shape(W / 2.0 - 7.0, 76.0, 14.0, 14.0, 7.0),
    ];
    if count > 2 {
        let (r, led) = (W / 2.0 - 6.5, 5.5);
        for i in 0..11 {
            let angle = std::f32::consts::PI * i as f32 / 10.0;
            let (x, y) = (W / 2.0 - angle.cos() * r, H - W / 2.0 + angle.sin() * r);
            leds.push(shape(x - led / 2.0, y - led / 2.0, led, led, led / 2.0));
        }
    }
    Drawing {
        w: W,
        h: H,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, W, H, W / 2.0)),
            (Part::Well, shape(W / 2.0 - 0.8, 0.0, 1.6, 52.0, 0.0)),
            (Part::Hub, shape(W / 2.0 - 6.5, 17.0, 13.0, 28.0, 6.5)),
        ],
        leds,
    }
}

/// A mouse mat: cloth with a lit edge, clockwise from the top left corner.
fn mat() -> Drawing {
    const W: f32 = 270.0;
    const H: f32 = 214.0;
    const RIM: f32 = 9.0;
    const LONG: usize = 18;
    const SHORT: usize = 14;
    let bar = 4.0;
    let mid = RIM / 2.0;
    let (sx, sy) = (
        (W - 2.0 * RIM) / LONG as f32,
        (H - 2.0 * RIM) / SHORT as f32,
    );
    let across = |i: usize, y: f32| {
        let x = RIM + i as f32 * sx;
        shape(x + 1.0, y - bar / 2.0, sx - 2.0, bar, bar / 2.0)
    };
    let down = |i: usize, x: f32| {
        let y = RIM + i as f32 * sy;
        shape(x - bar / 2.0, y + 1.0, bar, sy - 2.0, bar / 2.0)
    };
    let mut leds: Vec<Shape> = (0..LONG).map(|i| across(i, mid)).collect();
    leds.extend((0..SHORT).map(|i| down(i, W - mid)));
    leds.extend((0..LONG).rev().map(|i| across(i, H - mid)));
    leds.extend((0..SHORT).rev().map(|i| down(i, mid)));
    Drawing {
        w: W,
        h: H,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, W, H, 13.0)),
            (
                Part::Well,
                shape(RIM, RIM, W - 2.0 * RIM, H - 2.0 * RIM, 6.0),
            ),
        ],
        leds,
    }
}

fn fans(count: usize) -> Drawing {
    const SIZE: f32 = 120.0;
    const RING: f32 = 48.0;
    const WELL: f32 = 82.0;
    const HUB: f32 = 34.0;
    const LED: f32 = 8.0;
    let mut bodies = Vec::new();
    let mut leds = Vec::new();
    for fan in 0..count {
        let left = fan as f32 * (SIZE + 5.0);
        let round = |d: f32| {
            let at = (SIZE - d) / 2.0;
            shape(left + at, at, d, d, d / 2.0)
        };
        bodies.push((Part::Body, shape(left, 0.0, SIZE, SIZE, 14.0)));
        bodies.push((Part::Well, round(WELL)));
        bodies.push((Part::Hub, round(HUB)));
        for i in 0..FAN_LEDS {
            let angle = i as f32 / FAN_LEDS as f32 * std::f32::consts::TAU;
            let (cx, cy) = (
                left + SIZE / 2.0 + angle.sin() * RING,
                SIZE / 2.0 - angle.cos() * RING,
            );
            leds.push(shape(cx - LED / 2.0, cy - LED / 2.0, LED, LED, LED / 2.0));
        }
    }
    Drawing {
        w: count as f32 * (SIZE + 5.0) - 5.0,
        h: SIZE,
        bodies,
        leds,
    }
}

fn memory() -> Drawing {
    let mut bodies = Vec::new();
    let mut leds = Vec::new();
    for stick in 0..2 {
        let x = stick as f32 * 27.0;
        bodies.push((Part::Body, shape(x, 0.0, 21.0, 124.0, 7.0)));
        for i in 0..8 {
            leds.push(shape(x + 6.0, 8.5 + i as f32 * 14.0, 9.0, 9.0, 2.5));
        }
    }
    Drawing {
        w: 48.0,
        h: 124.0,
        bodies,
        leds,
    }
}

fn headset() -> Drawing {
    let bodies = vec![
        (Part::Band, shape(11.0, 0.0, 98.0, 60.0, 49.0)),
        (Part::Body, shape(0.0, 46.0, 32.0, 62.0, 15.0)),
        (Part::Body, shape(88.0, 46.0, 32.0, 62.0, 15.0)),
    ];
    let led = |x: f32, i: u8| shape(x, 58.5 + f32::from(i) * 14.0, 9.0, 9.0, 2.5);
    let ears = [11.5, 99.5];
    let leds = ears.iter().flat_map(|x| (0..3).map(move |i| led(*x, i)));
    Drawing {
        w: 120.0,
        h: 108.0,
        bodies,
        leds: leds.collect(),
    }
}

fn strip(leds: usize) -> Drawing {
    let count = leds.clamp(1, 48);
    let step = if count <= 24 {
        18.0
    } else {
        432.0 / count as f32
    };
    let led = (step * 0.68).min(9.0);
    let w = count as f32 * step + 12.0;
    Drawing {
        w,
        h: 17.0,
        bodies: vec![(Part::Body, shape(0.0, 0.0, w, 17.0, 8.5))],
        leds: (0..count)
            .map(|i| {
                let x = 6.0 + (i as f32 + 0.5) * step - led / 2.0;
                shape(x, (17.0 - led) / 2.0, led, led, led * 0.28)
            })
            .collect(),
    }
}

/// A compact board with a touchpad below.
fn laptop() -> Drawing {
    let mut keys = keyboard(61);
    let (w, h) = (keys.w + 20.0, 214.0);
    for led in &mut keys.leds {
        led.x += 10.0;
        led.y += 14.0;
    }
    Drawing {
        w,
        h,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, w, h, 13.0)),
            (
                Part::Well,
                shape((w - 116.0) / 2.0, 134.0, 116.0, 68.0, 6.0),
            ),
        ],
        leds: keys.leds,
    }
}

fn keypad() -> Drawing {
    let leds = (0..20u8).map(|i| {
        let (column, row) = (f32::from(i % 5), f32::from(i / 5));
        shape(9.0 + column * KEY, 9.0 + row * KEY, 15.5, 15.5, 3.5)
    });
    let (w, h) = (5.0 * KEY + 14.0, 142.0);
    Drawing {
        w,
        h,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, w, h, 14.0)),
            (Part::Well, shape(14.0, 92.0, w - 28.0, 36.0, 10.0)),
        ],
        leds: leds.collect(),
    }
}

/// A bulb: its light is the one LED.
fn lamp() -> Drawing {
    Drawing {
        w: 70.0,
        h: 104.0,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, 70.0, 70.0, 35.0)),
            (Part::Body, shape(21.0, 60.0, 28.0, 22.0, 4.0)),
            (Part::Hub, shape(23.0, 85.0, 24.0, 6.0, 3.0)),
            (Part::Hub, shape(27.0, 94.0, 16.0, 6.0, 3.0)),
        ],
        leds: vec![shape(8.0, 8.0, 54.0, 54.0, 27.0)],
    }
}

/// Processor, memory and card slots, lit along both edges.
fn mainboard() -> Drawing {
    const SIDE: f32 = 184.0;
    let mut bodies = vec![
        (Part::Body, shape(0.0, 0.0, SIDE, SIDE, 9.0)),
        (Part::Well, shape(48.0, 30.0, 52.0, 52.0, 5.0)),
        (Part::Hub, shape(60.0, 42.0, 28.0, 28.0, 3.0)),
    ];
    bodies.extend((0..4u8).map(|i| {
        let x = 114.0 + f32::from(i) * 11.0;
        (Part::Well, shape(x, 18.0, 6.0, 78.0, 2.0))
    }));
    bodies.extend([112.0, 134.0, 156.0].map(|y| (Part::Well, shape(34.0, y, 108.0, 8.0, 2.0))));
    let edge = |x: f32, count: u8| {
        let led = move |i: u8| shape(x, 14.0 + f32::from(i) * 16.0, 6.0, 11.0, 3.0);
        (0..count).map(led)
    };
    Drawing {
        w: SIDE,
        h: SIDE,
        bodies,
        leds: edge(12.0, 6).chain(edge(SIDE - 18.0, 10)).collect(),
    }
}

/// A graphics card seen from its fans, with a lit bar.
fn card() -> Drawing {
    const W: f32 = 280.0;
    const FAN: f32 = 80.0;
    let mut bodies = vec![(Part::Body, shape(0.0, 0.0, W, 116.0, 11.0))];
    for i in 0..3u8 {
        let x = 10.0 + f32::from(i) * 90.0;
        bodies.push((Part::Well, shape(x, 26.0, FAN, FAN, FAN / 2.0)));
        bodies.push((Part::Hub, shape(x + 27.0, 53.0, 26.0, 26.0, 13.0)));
    }
    let leds = (0..20u8).map(|i| shape(11.0 + f32::from(i) * 13.0, 10.0, 11.0, 6.0, 3.0));
    Drawing {
        w: W,
        h: 116.0,
        bodies,
        leds: leds.collect(),
    }
}

/// A small box with the strip it drives.
fn controller(leds: usize) -> Drawing {
    const BOX: f32 = 84.0;
    const DOWN: f32 = 54.0;
    let mut strip = strip(leds);
    let w = strip.w.max(BOX);
    let left = (w - strip.w) / 2.0;
    for part in &mut strip.bodies {
        part.1.x += left;
        part.1.y += DOWN;
    }
    for led in &mut strip.leds {
        led.x += left;
        led.y += DOWN;
    }
    let x = (w - BOX) / 2.0;
    strip.bodies.extend([
        (Part::Hub, shape(w / 2.0 - 1.5, 38.0, 3.0, 17.0, 0.0)),
        (Part::Body, shape(x, 0.0, BOX, 40.0, 8.0)),
    ]);
    strip.bodies.extend((0..4u8).map(|i| {
        let x = x + 12.0 + f32::from(i) * 16.0;
        (Part::Well, shape(x, 14.0, 12.0, 12.0, 2.5))
    }));
    Drawing {
        w,
        h: strip.h + DOWN,
        ..strip
    }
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
    let mut drawing = match look {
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
    drawing.leds.truncate(MAX_LEDS);
    drawing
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
            (led.x + led.w / 2.0) / drawing.w,
            (led.y + led.h / 2.0) / drawing.h,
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
        .flat_map(|g| (300..=2400).step_by(100).map(move |limit| (g, limit)))
    {
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut width = 0.0;
        let mut group = None;
        for &i in &order {
            let d = &drawings[i];
            let other = grouped && group.is_some_and(|g| g != looks[i].group());
            if width > 0.0 && (other || width + GAP + d.w > limit as f32) {
                rows.push(Vec::new());
                width = 0.0;
            }
            group = Some(looks[i].group());
            width += if width > 0.0 { GAP } else { 0.0 } + d.w;
            rows.last_mut().expect("a row").push(i);
        }
        let row_w = |row: &[usize]| {
            row.iter().map(|i| drawings[*i].w).sum::<f32>()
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
                w: d.w,
                h: d.h,
                bodies: d.bodies.clone(),
                leds: d.leds.clone(),
                real: real_leds(d, s),
                region: s.region,
                orientation: s.orientation,
                brightness: s.brightness,
                online: s.online,
                on_mat: pair.is_some_and(|(_, mouse)| mouse == i),
            });
        };
        let mut y = 0.0;
        for row in &rows {
            let h = row.iter().map(|i| drawings[*i].h).fold(0.0, f32::max);
            let mut x = (w - row_w(row)) / 2.0;
            for i in row {
                let d = &drawings[*i];
                // One ground line per row, so the names line up.
                let top = y + h - d.h;
                place(*i, x, top);
                if let Some((mat, mouse)) = pair.filter(|(mat, _)| mat == i) {
                    let (mat, d) = (&drawings[mat], &drawings[mouse]);
                    // Above the middle: its name is written below it.
                    place(mouse, x + (mat.w - d.w) / 2.0, top + (mat.h - d.h) * 0.36);
                }
                x += d.w + GAP;
            }
            y += h + ROW_GAP;
        }
        // Small setups keep a sensible size instead of filling the stage.
        let h = (y - ROW_GAP).max(MIN_HEIGHT);
        let fit = (aspect / w).min(1.0 / h);
        let scale = if grouped { fit * 1.3 } else { fit };
        if best.as_ref().is_none_or(|(s, _)| scale > *s * 1.001) {
            best = Some((scale, Scene { devices, w, h }));
        }
    }
    let mut scene = best.map(|(_, scene)| scene).unwrap_or_default();
    // Centre vertically when the minimum height added room.
    let used = scene.devices.iter().map(|d| d.y + d.h).fold(0.0, f32::max);
    for device in &mut scene.devices {
        device.y += (scene.h - used) / 2.0;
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

/// The effect canvas itself as an image (tiles, layout background).
pub fn canvas_image(canvas: &Canvas) -> Image {
    let (w, h) = (canvas.width(), canvas.height());
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(w as u32, h as u32);
    for (i, out) in buffer.make_mut_slice().iter_mut().enumerate() {
        let [r, g, b] = canvas.get(i % w, i / w).unwrap_or_default().to_array();
        *out = Rgb8Pixel::new(r, g, b);
    }
    Image::from_rgb8(buffer)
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
            assert!(a.x >= -0.01 && a.y >= -0.01);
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
    fn every_drawing_keeps_its_leds_inside() {
        use Look::*;
        for look in [
            Laptop, Keyboard, Keypad, Mat, Mouse, Headset, Lamp, Mainboard, Card, Fans, Cooler,
            Memory, Controller, Strip,
        ] {
            for leds in [1, 3, 20, 61, 87, 104, 300] {
                let d = draw(look, leds);
                assert!(!d.leds.is_empty());
                for s in d.leds.iter().chain(d.bodies.iter().map(|(_, s)| s)) {
                    assert!(s.x >= -0.01 && s.x + s.w <= d.w + 0.01, "{look:?} {leds}");
                    assert!(s.y >= -0.01 && s.y + s.h <= d.h + 0.01, "{look:?} {leds}");
                }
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
