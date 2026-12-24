//! Geometry of the preview stage: draws each device by kind and LED count,
//! packs the devices into rows and colours them from an effect canvas.

use crate::targets::{Own, Span};
use freergb_core::{Canvas, Orientation, Region, Rgb};
use freergb_effects::EffectSpec;
use slint::{Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// What a drawn part is made of; the page has one look for each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    /// Housing seen from above.
    Body,
    /// A recess in the housing.
    Inset,
    /// Fan: frame, light ring and blades; its LEDs are the ring.
    Fan,
    /// Headband of a headset.
    Band,
    /// A seam between two parts.
    Seam,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    /// The device this belongs to; differs from `id` for parts of a motherboard.
    pub device: String,
    /// Whether the name is written below it.
    pub caption: bool,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub bodies: Vec<(Part, Shape)>,
    pub leds: Vec<Shape>,
    pub emitter: Emitter,
    /// Which LED of the real device each drawn one stands for.
    pub real: Vec<usize>,
    pub region: Region,
    pub orientation: Orientation,
    pub brightness: f32,
    pub online: bool,
}

/// How the LEDs of a device are seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Emitter {
    /// Under dark key caps: through the legend and between the keys.
    Keys,
    /// Behind a diffuser, so neighbours run into each other.
    Bare,
    /// Drawn as the ring of [`Part::Fan`].
    Ring,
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
const GAP: f32 = 44.0;
/// Between rows, with room for the names.
const ROW_GAP: f32 = 72.0;
const MIN_HEIGHT: f32 = 210.0;

fn shape(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape { x, y, w, h, r }
}

#[derive(Clone)]
struct Drawing {
    w: f32,
    h: f32,
    bodies: Vec<(Part, Shape)>,
    leds: Vec<Shape>,
    emitter: Emitter,
}

/// A 75 %-style board: five rows with the usual wide keys.
fn keyboard() -> Drawing {
    const ROWS: [&[f32]; 6] = [
        &[1.0; 15],
        &[
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0,
        ],
        &[
            1.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.5,
        ],
        &[
            1.75, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.25,
        ],
        &[
            2.25, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.75, 1.0,
        ],
        &[1.25, 1.25, 1.25, 6.25, 1.0, 1.0, 1.0, 1.0, 1.0],
    ];
    const KEY: f32 = 27.0;
    let mut leds = Vec::new();
    for (row, keys) in ROWS.iter().enumerate() {
        let mut x = 9.0;
        for key in *keys {
            leds.push(shape(
                x,
                9.0 + row as f32 * KEY,
                key * KEY - 4.0,
                KEY - 4.0,
                4.0,
            ));
            x += key * KEY;
        }
    }
    let (w, h) = (15.0 * KEY + 14.0, 6.0 * KEY + 14.0);
    Drawing {
        w,
        h,
        bodies: vec![(Part::Body, shape(0.0, 0.0, w, h, 10.0))],
        leds,
        emitter: Emitter::Keys,
    }
}

fn mouse() -> Drawing {
    let (w, h) = (70.0, 124.0);
    let mut leds = vec![
        shape(33.0, 20.0, 4.0, 20.0, 2.0),
        shape(29.0, 88.0, 12.0, 12.0, 6.0),
    ];
    for i in 0..5 {
        let y = 46.0 + i as f32 * 9.0;
        leds.push(shape(3.0, y, 2.0, 9.0, 0.0));
        leds.push(shape(w - 5.0, y, 2.0, 9.0, 0.0));
    }
    Drawing {
        w,
        h,
        bodies: vec![
            (Part::Body, shape(0.0, 0.0, w, h, 33.0)),
            (Part::Seam, shape(34.5, 2.0, 1.0, 50.0, 0.0)),
            (Part::Inset, shape(29.0, 14.0, 12.0, 32.0, 6.0)),
        ],
        leds,
        emitter: Emitter::Bare,
    }
}

fn fans(count: usize) -> Drawing {
    const SIZE: f32 = 118.0;
    const RING: f32 = 50.0;
    let mut bodies = Vec::new();
    let mut leds = Vec::new();
    for fan in 0..count {
        let left = fan as f32 * (SIZE + 2.0);
        bodies.push((Part::Fan, shape(left, 0.0, SIZE, SIZE, 10.0)));
        for i in 0..FAN_LEDS {
            let angle = i as f32 / FAN_LEDS as f32 * std::f32::consts::TAU;
            let (cx, cy) = (
                left + SIZE / 2.0 + angle.sin() * RING,
                SIZE / 2.0 - angle.cos() * RING,
            );
            leds.push(shape(cx - 4.0, cy - 4.0, 8.0, 8.0, 4.0));
        }
    }
    Drawing {
        w: count as f32 * (SIZE + 2.0) - 2.0,
        h: SIZE,
        bodies,
        leds,
        emitter: Emitter::Ring,
    }
}

fn memory(count: usize) -> Drawing {
    let mut bodies = Vec::new();
    let mut leds = Vec::new();
    // One device per stick, or OpenRGB's pairs.
    let sticks = if count > 10 { 2 } else { 1 };
    for stick in 0..sticks {
        let x = stick as f32 * 26.0;
        bodies.push((Part::Body, shape(x, 0.0, 18.0, 124.0, 4.0)));
        for i in 0..8 {
            leds.push(shape(x + 6.0, 6.0 + i as f32 * 14.0, 6.0, 14.0, 0.0));
        }
    }
    Drawing {
        w: if sticks == 2 { 44.0 } else { 18.0 },
        h: 124.0,
        bodies,
        leds,
        emitter: Emitter::Bare,
    }
}

fn headset() -> Drawing {
    let bodies = vec![
        (Part::Band, shape(11.0, 0.0, 98.0, 60.0, 49.0)),
        (Part::Body, shape(0.0, 46.0, 30.0, 62.0, 13.0)),
        (Part::Body, shape(90.0, 46.0, 30.0, 62.0, 13.0)),
    ];
    let leds = vec![
        shape(10.0, 72.0, 10.0, 10.0, 5.0),
        shape(100.0, 72.0, 10.0, 10.0, 5.0),
    ];
    Drawing {
        w: 120.0,
        h: 108.0,
        bodies,
        leds,
        emitter: Emitter::Bare,
    }
}

fn strip(leds: usize) -> Drawing {
    let count = leds.clamp(1, 48);
    let step = if count <= 24 {
        18.0
    } else {
        432.0 / count as f32
    };
    let w = count as f32 * step + 12.0;
    Drawing {
        w,
        h: 16.0,
        bodies: vec![(Part::Body, shape(0.0, 0.0, w, 16.0, 8.0))],
        leds: (0..count)
            .map(|i| shape(6.0 + i as f32 * step, 5.0, step, 6.0, 0.0))
            .collect(),
        emitter: Emitter::Bare,
    }
}

fn draw(kind: &str, leds: usize) -> Drawing {
    let mut drawing = match kind {
        "Keyboard" => keyboard(),
        "Mouse" => mouse(),
        "FanHub" => fans((leds / 20).clamp(1, 4)),
        "Cooler" => fans(1),
        "Memory" => memory(leds),
        "Headset" => headset(),
        _ => strip(leds),
    };
    drawing.leds.truncate(MAX_LEDS);
    drawing
}

/// What the scene needs to know about a device from `devices.list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub leds: usize,
    /// Real positions (0..1) of the LEDs, once known.
    pub places: Vec<(f32, f32)>,
    pub region: Region,
    pub orientation: Orientation,
    pub brightness: f32,
    pub online: bool,
    /// What is wired to a motherboard, each part with a place of its own.
    pub parts: Vec<PartSource>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartSource {
    pub id: String,
    pub name: String,
    /// A light ring instead of a line.
    pub ring: bool,
    /// One of the fans, of which there are often many alike.
    pub fan: bool,
    /// First LED within the device.
    pub start: usize,
    pub leds: usize,
    pub region: Region,
    pub orientation: Orientation,
}

/// Side of a drawn fan.
const FAN: f32 = 118.0;

/// The parts of a motherboard inside the outline of the case, placed towards
/// each other as on the canvas. Positions are relative to the case.
fn case(source: &Source) -> Vec<Device> {
    let places = || source.parts.iter().map(|p| p.region);
    let left = places().map(|r| r.x).fold(1.0, f32::min);
    let top = places().map(|r| r.y).fold(1.0, f32::min);
    let right = places().map(|r| r.x + r.w).fold(0.0, f32::max);
    let bottom = places().map(|r| r.y + r.h).fold(0.0, f32::max);
    // The scale at which a usual fan has its usual size.
    let rings: Vec<Region> = source
        .parts
        .iter()
        .filter(|p| p.ring)
        .map(|p| p.region)
        .collect();
    let scale = |size: fn(&Region) -> f32, whole: f32| {
        if rings.is_empty() {
            return 600.0 / whole;
        }
        let mean = rings.iter().map(size).sum::<f32>() / rings.len() as f32;
        (FAN / mean).min(1200.0 / whole)
    };
    const EDGE: f32 = 14.0;
    let (sx, sy) = (scale(|r| r.w, right - left), scale(|r| r.h, bottom - top));
    let (w, h) = (
        (right - left) * sx + 2.0 * EDGE,
        (bottom - top) * sy + 2.0 * EDGE,
    );
    let device = |id: &str, name: &str, region| Device {
        id: id.to_owned(),
        device: source.id.clone(),
        caption: false,
        name: name.to_owned(),
        x: 0.0,
        y: 0.0,
        w,
        h,
        bodies: Vec::new(),
        leds: Vec::new(),
        emitter: Emitter::Bare,
        real: Vec::new(),
        region,
        orientation: Orientation::default(),
        brightness: source.brightness,
        online: source.online,
    };
    let outline = Region {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    };
    let mut out = vec![Device {
        caption: true,
        bodies: vec![(Part::Body, shape(0.0, 0.0, w, h, 16.0))],
        ..device(&source.id, &source.name, outline)
    }];
    for part in &source.parts {
        let r = part.region;
        let (pw, ph) = (r.w * sx, r.h * sy);
        let (px, py) = (EDGE + (r.x - left) * sx, EDGE + (r.y - top) * sy);
        let mut drawn = device(&part.id, &part.name, r);
        let last = part.leds.saturating_sub(1);
        if part.ring {
            // Round, also where the place is not square.
            let size = pw.min(ph);
            let fan = scaled(fans(1), size / FAN);
            (drawn.w, drawn.h) = (size, size);
            drawn.x = px + (pw - size) / 2.0;
            drawn.y = py + (ph - size) / 2.0;
            let far = |i: usize, x: f32, y: f32| {
                let (u, v) = freergb_core::ring_position(i, part.leds);
                let (u, v) = part.orientation.apply(u, v);
                (u - x).powi(2) + (v - y).powi(2)
            };
            drawn.real = fan
                .leds
                .iter()
                .map(|led| {
                    let x = (led.x + led.w / 2.0) / size;
                    let y = (led.y + led.h / 2.0) / size;
                    let nearest = (0..part.leds)
                        .min_by(|a, b| far(*a, x, y).total_cmp(&far(*b, x, y)))
                        .unwrap_or(0);
                    part.start + nearest
                })
                .collect();
            drawn.bodies = fan.bodies;
            drawn.leds = fan.leds;
            drawn.emitter = Emitter::Ring;
        } else {
            const THICK: f32 = 12.0;
            let upright = part.orientation.apply(0.0, 0.5).0 == 0.5;
            let count = part.leds.clamp(1, 48);
            let step = if upright { ph } else { pw } / count as f32;
            if upright {
                (drawn.x, drawn.y) = (px + (pw - THICK) / 2.0, py);
                (drawn.w, drawn.h) = (THICK, ph);
            } else {
                (drawn.x, drawn.y) = (px, py + (ph - THICK) / 2.0);
                (drawn.w, drawn.h) = (pw, THICK);
            }
            drawn.bodies = vec![(Part::Body, shape(0.0, 0.0, drawn.w, drawn.h, 5.0))];
            for i in 0..count {
                let (x, y) = freergb_core::line_position(i, count);
                let (x, y) = part.orientation.apply(x, y);
                let (lw, lh) = if upright { (6.0, step) } else { (step, 6.0) };
                drawn.leds.push(shape(
                    x * drawn.w - lw / 2.0,
                    y * drawn.h - lh / 2.0,
                    lw,
                    lh,
                    0.0,
                ));
                drawn
                    .real
                    .push(part.start + (i * part.leds / count).min(last));
            }
        }
        out.push(drawn);
    }
    out
}

fn scaled(mut drawing: Drawing, by: f32) -> Drawing {
    drawing.w *= by;
    drawing.h *= by;
    let bodies = drawing.bodies.iter_mut().map(|(_, s)| s);
    for s in bodies.chain(&mut drawing.leds) {
        for v in [&mut s.x, &mut s.y, &mut s.w, &mut s.h, &mut s.r] {
            *v *= by;
        }
    }
    drawing
}

/// What one entry of the scene consists of, at positions relative to it.
fn drawn(source: &Source) -> Vec<Device> {
    if !source.parts.is_empty() {
        return case(source);
    }
    let d = draw(&source.kind, source.leds);
    vec![Device {
        id: source.id.clone(),
        device: source.id.clone(),
        caption: true,
        name: source.name.clone(),
        x: 0.0,
        y: 0.0,
        w: d.w,
        h: d.h,
        real: real_leds(&d, source),
        bodies: d.bodies,
        leds: d.leds,
        emitter: d.emitter,
        region: source.region,
        orientation: source.orientation,
        brightness: source.brightness,
        online: source.online,
    }]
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
/// shows them largest on a stage with the given aspect ratio.
pub fn arrange(sources: &[Source], aspect: f32) -> Scene {
    // The first of each entry is as large as the whole.
    let entries: Vec<Vec<Device>> = sources.iter().map(drawn).collect();
    let drawings: Vec<&Device> = entries.iter().map(|e| &e[0]).collect();
    // Flat strips go below the rest instead of breaking up the rows.
    let mut order: Vec<usize> = (0..drawings.len()).collect();
    order.sort_by_key(|i| drawings[*i].h < 40.0);
    let mut best: Option<(f32, Scene)> = None;
    for limit in (300..=2400).step_by(100) {
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut width = 0.0;
        for &i in &order {
            let d = drawings[i];
            if width > 0.0 && width + GAP + d.w > limit as f32 {
                rows.push(Vec::new());
                width = 0.0;
            }
            width += if width > 0.0 { GAP } else { 0.0 } + d.w;
            rows.last_mut().expect("a row").push(i);
        }
        let row_w = |row: &[usize]| {
            row.iter().map(|i| drawings[*i].w).sum::<f32>()
                + GAP * row.len().saturating_sub(1) as f32
        };
        let w = rows.iter().map(|r| row_w(r)).fold(1.0, f32::max);
        let mut devices = Vec::new();
        let mut y = 0.0;
        for row in &rows {
            let h = row.iter().map(|i| drawings[*i].h).fold(0.0, f32::max);
            let mut x = (w - row_w(row)) / 2.0;
            for i in row {
                let d = drawings[*i];
                for part in &entries[*i] {
                    devices.push(Device {
                        x: x + part.x,
                        // One ground line per row, so the names line up.
                        y: y + h - d.h + part.y,
                        ..part.clone()
                    });
                }
                x += d.w + GAP;
            }
            y += h + ROW_GAP;
        }
        // Small setups keep a sensible size instead of filling the stage.
        let h = (y - ROW_GAP).max(MIN_HEIGHT);
        let scale = (aspect / w).min(1.0 / h);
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

/// Pixels of the light image per scene unit.
const LIGHT_SCALE: f32 = 0.4;
/// How far the light image extends past the scene.
pub const REACH: f32 = 40.0;

/// Three box blurs in a row, close to a Gaussian of about `radius` pixels.
fn blur(light: &mut [[f32; 3]], w: usize, h: usize, radius: usize) {
    let mut other = vec![[0.0f32; 3]; light.len()];
    let share = 1.0 / (2 * radius + 1) as f32;
    let mut sums = vec![[0.0f32; 3]; w];
    for _ in 0..3 {
        for (from, to) in light.chunks_exact(w).zip(other.chunks_exact_mut(w)) {
            let mut sum = [0.0f32; 3];
            for x in 0..w + radius {
                if x < w {
                    sum = std::array::from_fn(|c| sum[c] + from[x][c]);
                }
                if x > 2 * radius {
                    let gone = from[x - 2 * radius - 1];
                    sum = std::array::from_fn(|c| sum[c] - gone[c]);
                }
                if x >= radius {
                    to[x - radius] = sum.map(|v| v * share);
                }
            }
        }
        // Down the columns, but a whole row at a time: that is much faster.
        sums.fill([0.0; 3]);
        let row = |y: usize| y * w..(y + 1) * w;
        for y in 0..h + radius {
            if y < h {
                for (sum, new) in sums.iter_mut().zip(&other[row(y)]) {
                    *sum = std::array::from_fn(|c| sum[c] + new[c]);
                }
            }
            if y > 2 * radius {
                for (sum, gone) in sums.iter_mut().zip(&other[row(y - 2 * radius - 1)]) {
                    *sum = std::array::from_fn(|c| sum[c] - gone[c]);
                }
            }
            if y >= radius {
                for (out, sum) in light[row(y - radius)].iter_mut().zip(&sums) {
                    *out = sum.map(|v| v * share);
                }
            }
        }
    }
}

/// Light that the LEDs throw on their surroundings: bright right next to them
/// and gone within a few centimetres. Transparent, so it works on any ground.
pub fn glow(scene: &Scene, colors: &[Vec<Rgb>]) -> Image {
    let w = ((scene.w + 2.0 * REACH) * LIGHT_SCALE).ceil().max(1.0) as usize;
    let h = ((scene.h + 2.0 * REACH) * LIGHT_SCALE).ceil().max(1.0) as usize;
    let mut near = vec![[0.0f32; 3]; w * h];
    for (device, colors) in scene.devices.iter().zip(colors) {
        if !device.online {
            continue;
        }
        for (led, color) in device.leds.iter().zip(colors) {
            let c = color.to_array().map(f32::from);
            let left = (device.x + led.x + REACH) * LIGHT_SCALE;
            let top = (device.y + led.y + REACH) * LIGHT_SCALE;
            let (right, bottom) = (left + led.w * LIGHT_SCALE, top + led.h * LIGHT_SCALE);
            for y in top as usize..(bottom.ceil() as usize).min(h) {
                for x in left as usize..(right.ceil() as usize).min(w) {
                    // Share of the pixel that the LED covers.
                    let cover = |from: f32, to: f32, at: usize| {
                        (to.min(at as f32 + 1.0) - from.max(at as f32)).max(0.0)
                    };
                    let share = cover(left, right, x) * cover(top, bottom, y);
                    for i in 0..3 {
                        near[y * w + x][i] += c[i] * share;
                    }
                }
            }
        }
    }
    blur(&mut near, w, h, 1);
    let mut far = near.clone();
    blur(&mut far, w, h, 4);
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    for ((out, near), far) in buffer.make_mut_slice().iter_mut().zip(&near).zip(&far) {
        let light: [f32; 3] = std::array::from_fn(|i| near[i] * 0.62 + far[i] * 0.42);
        let peak = light[0].max(light[1]).max(light[2]);
        if peak >= 1.0 {
            let [r, g, b] = light.map(|v| (v / peak * 255.0) as u8);
            *out = Rgba8Pixel::new(r, g, b, peak.min(255.0) as u8);
        }
    }
    Image::from_rgba8(buffer)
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

/// A canvas as a tile image; `quiet` takes back its colours, so that a page
/// full of tiles does not outshine the one in use.
pub fn tile_image(canvas: &Canvas, quiet: bool) -> Image {
    let (w, h) = (canvas.width(), canvas.height());
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(w as u32, h as u32);
    for (i, out) in buffer.make_mut_slice().iter_mut().enumerate() {
        let mut c = canvas.get(i % w, i / w).unwrap_or_default().to_array();
        if quiet {
            let [r, g, b] = c.map(f32::from);
            let grey = 0.3 * r + 0.5 * g + 0.2 * b;
            c = [r, g, b].map(|v| ((grey + (v - grey) * 0.5) * 0.7) as u8 + 14);
        }
        *out = Rgb8Pixel::new(c[0], c[1], c[2]);
    }
    Image::from_rgb8(buffer)
}

/// Every pixel of the canvas as a round LED, on a tile-sized canvas.
pub fn dots(canvas: &Canvas, pitch: usize) -> Canvas {
    let mut out = Canvas::new(canvas.width() * pitch, canvas.height() * pitch);
    let half = pitch as f32 / 2.0;
    for y in 0..out.height() {
        for x in 0..out.width() {
            let c = canvas.get(x / pitch, y / pitch).unwrap_or_default();
            let off = |v: usize| (v % pitch) as f32 + 0.5 - half;
            let edge = (half - off(x).hypot(off(y))).clamp(0.0, 1.0);
            let [r, g, b] = c.to_array().map(|v| (f32::from(v) * edge) as u8);
            out.set(x, y, Rgb::new(r, g, b));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(kind: &str, leds: usize) -> Source {
        Source {
            id: kind.into(),
            name: kind.into(),
            kind: kind.into(),
            leds,
            places: Vec::new(),
            region: Region::FULL,
            orientation: Orientation::default(),
            brightness: 1.0,
            online: true,
            parts: Vec::new(),
        }
    }

    #[test]
    fn parts_keep_their_places_towards_each_other() {
        let part = |id: &str, ring, start, x, y| PartSource {
            id: id.into(),
            name: id.into(),
            ring,
            fan: ring,
            start,
            leds: 12,
            region: Region {
                x,
                y,
                w: 0.2,
                h: 0.3,
            },
            orientation: Orientation::default(),
        };
        let mut board = source("LightingController", 40);
        board.parts = vec![
            part("a", true, 1, 0.1, 0.0),
            part("b", true, 13, 0.4, 0.5),
            part("c", false, 25, 0.1, 0.5),
        ];
        let turned = &mut board.parts[1].orientation;
        *turned = serde_json::from_str(r#"{"rotation":90}"#).unwrap();
        let scene = arrange(&[source("Mouse", 2), board], 2.4);
        let find = |id: &str| scene.devices.iter().find(|d| d.id == id).unwrap();
        let (case, a, b, c) = (find("LightingController"), find("a"), find("b"), find("c"));
        assert!(a.x < b.x && a.y < b.y && c.y > a.y);
        for part in [a, b, c] {
            assert_eq!(part.device, "LightingController");
            assert!(part.x >= case.x && part.x + part.w <= case.x + case.w);
            assert!(part.y >= case.y && part.y + part.h <= case.y + case.h);
            assert_eq!(part.real.len(), part.leds.len());
        }
        assert_eq!((a.real[0], c.real[0], c.real[11]), (1, 25, 36));
        // Turned clockwise, the first LED is at the right.
        assert_eq!(b.real[FAN_LEDS / 4], 13);
    }

    #[test]
    fn a_single_ram_stick_is_drawn_as_one() {
        let (one, two) = (draw("Memory", 8), draw("Memory", 16));
        assert_eq!((one.bodies.len(), one.leds.len()), (1, 8));
        assert_eq!((two.bodies.len(), two.leds.len()), (2, 16));
        assert!(one.w < two.w);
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
    fn blur_spreads_light_evenly_and_keeps_its_amount() {
        let (w, h) = (31, 27);
        let mut light = vec![[0.0f32; 3]; w * h];
        light[13 * w + 15] = [900.0, 90.0, 0.0];
        blur(&mut light, w, h, 2);
        let at = |x: usize, y: usize| light[y * w + x];
        let total: f32 = light.iter().map(|c| c[0]).sum();
        assert!((total - 900.0).abs() < 0.1, "{total}");
        for d in 1..=6 {
            let sides = [at(15 - d, 13), at(15, 13 - d), at(15, 13 + d)];
            for side in sides {
                assert!((side[0] - at(15 + d, 13)[0]).abs() < 0.01, "{d}");
            }
            assert!(at(15 + d, 13)[0] < at(14 + d, 13)[0], "{d}");
        }
        assert!(at(15 + 7, 13)[0].abs() < 0.01);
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
        assert_eq!((keys[0], keys[14]), (2, 3), "Escape and the last top key");
        let shown = [Rgb::RED, Rgb::RED, Rgb::GREEN, Rgb::RED];
        let c = real_colors(&scene.devices[0], &shown).unwrap();
        assert_eq!((c[0], c[14]), (Rgb::GREEN, Rgb::RED));
        assert_eq!(real_colors(&scene.devices[0], &shown[..2]), None);
    }
}
