//! Poison (API 1): slow clouds under five clear layers of light and dark that run
//! through each other, so every key and every fan blade keeps changing by itself.
//! Thin rings grow and drift over them.
//! An original effect. No allocator, imports, OS state or frame-count-dependent
//! randomness: every frame is a pure function of time and parameters.
#![no_std]
use core::panic::PanicInfo;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

/// The clouds are large and soft, so they need few cells. The fine layers change
/// from key to key and need more.
const CLOUD_W: usize = 22;
const CLOUD_H: usize = 13;
const FIELD_W: usize = 64;
const FIELD_H: usize = 32;
/// Width of the daemon canvas (320 x 200) in canvas heights, so rings stay round.
const ASPECT: f32 = 1.6;
/// Rings alive at once, evenly spread over their ages.
const RINGS: u32 = 20;
/// Seconds between the birth and the end of one ring.
const LIFE: f32 = 36.;
/// Growth of the radius in canvas heights per second.
const GROWTH: f32 = 0.017;

static mut FRAME: [u8; 128 * 64 * 3] = [0; 128 * 64 * 3];
/// Smoke as a few values per cell instead of a colour, so a layer changes only one
/// of them: see `PURPLE` and the ones after it.
static mut CLOUD: [[f32; 4]; CLOUD_W * CLOUD_H] = [[0.; 4]; CLOUD_W * CLOUD_H];
static mut SMOKE: [[f32; 5]; FIELD_W * FIELD_H] = [[0.; 5]; FIELD_W * FIELD_H];
/// Shade, from deep (0) through middle (0.5) to bright purple (1).
const PURPLE: usize = 0;
/// How much light is left.
const LIGHT: usize = 1;
/// How much of the two extra colours covers the purple.
const EXTRA: usize = 2;
/// How much of the pale layer lies on top. The clouds do not have it.
const PALE: usize = 4;
/// The finished colours, smoke first and rings over it.
static mut FIELD: [[f32; 3]; FIELD_W * FIELD_H] = [[0.; 3]; FIELD_W * FIELD_H];
/// Speed, brightness and balance.
static mut PARAMS: [f32; 3] = [1., 0.8, 0.5];
/// Deep, middle and bright purple, then the two extra colours and the pale one.
static mut COLORS: [[f32; 3]; 6] = [
    [0.071, 0.004, 0.176],
    [0.231, 0.024, 0.596],
    [0.333, 0.047, 0.557],
    [0.929, 0.643, 0.176],
    [0.392, 0.773, 0.635],
    [0.937, 0.922, 0.996],
];

struct Layer {
    /// Patches per canvas height.
    scale: f32,
    /// Drift in patches per second.
    drift: (f64, f64),
    /// Noise level where a patch begins, and one over the way to its densest.
    from: f32,
    slope: f32,
    strength: f32,
    /// Which value of the cell it pulls where.
    value: usize,
    to: f32,
}
const fn layer(
    scale: f32,
    drift: (f64, f64),
    (from, full): (f32, f32),
    strength: f32,
    (value, to): (usize, f32),
) -> Layer {
    Layer {
        scale,
        drift,
        from,
        slope: 1. / (full - from),
        strength,
        value,
        to,
    }
}
const DEEP: (usize, f32) = (PURPLE, 0.);
const MIDDLE: (usize, f32) = (PURPLE, 0.5);
const BRIGHT: (usize, f32) = (PURPLE, 1.);
const DARK: (usize, f32) = (LIGHT, 0.);
const LIGHT_UP: (usize, f32) = (LIGHT, 1.);
const GOLD: (usize, f32) = (EXTRA, 1.);
const TEAL: (usize, f32) = (EXTRA + 1, 1.);
const GLEAM: (usize, f32) = (PALE, 1.);
/// Large and slow, back to front, all pulled into wisps by one shared bend. The gold
/// comes in smaller patches, so that most of the time every fan catches some.
const CLOUDS: [Layer; 4] = [
    layer(1.5, (-0.16, 0.24), (0.35, 0.65), 1., MIDDLE),
    layer(1.9, (0.3, -0.2), (0.45, 0.75), 0.6, DARK),
    layer(2.4, (0.45, -0.6), (0.6, 0.76), 1., TEAL),
    layer(7.5, (-1.6, 0.9), (0.55, 0.7), 1., GOLD),
];
/// Small and quick. Few enough that each stays visible by itself: every one has a
/// shade, a size, a direction and a pace of its own.
const FINE: [Layer; 6] = [
    layer(11., (-3.6, 2.4), (0.5, 0.85), 0.95, DEEP),
    layer(15., (2.2, -5.2), (0.5, 0.85), 1., BRIGHT),
    layer(13., (4.7, 1.9), (0.45, 0.75), 0.95, DARK),
    layer(18., (-5.4, -3.6), (0.6, 0.9), 0.9, LIGHT_UP),
    layer(21., (2.4, 6.8), (0.5, 0.8), 0.9, DARK),
    // Sparse, so the purple stays purple.
    layer(14., (-2.9, 4.3), (0.88, 0.99), 0.65, GLEAM),
];
/// The noise repeats after this many patches, so drift wraps without a jump.
const PERIOD: i32 = 256;

fn floor(x: f32) -> f32 {
    let i = x as i32 as f32;
    if i > x {
        i - 1.
    } else {
        i
    }
}
fn sat(x: f32) -> f32 {
    x.clamp(0., 1.)
}
fn smooth(x: f32) -> f32 {
    x * x * (3. - 2. * x)
}
fn lerp(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}
fn sqrt(x: f32) -> f32 {
    if x <= 0. {
        return 0.;
    }
    let a = f32::from_bits((x.to_bits() >> 1) + 0x1fc00000);
    0.5 * (a + x / a)
}
fn hash(x: u32) -> f32 {
    let mut n = x.wrapping_add(0x9e3779b9);
    n = (n ^ (n >> 16)).wrapping_mul(0x21f0aaad);
    n = (n ^ (n >> 15)).wrapping_mul(0x735a2d97);
    ((n ^ (n >> 15)) >> 8) as f32 / 16777216.
}
/// Random level of one patch.
fn patch(x: i32, y: i32, seed: u32) -> f32 {
    let (x, y) = ((x & (PERIOD - 1)) as u32, (y & (PERIOD - 1)) as u32);
    hash(
        x.wrapping_mul(0x1f1f)
            .wrapping_add(y.wrapping_mul(0x3d4d51))
            .wrapping_add(seed),
    )
}
/// Distance drifted at `rate` patches per second, within one period. Counted in
/// f64, so the movement is as smooth after weeks as in the first second.
fn drifted(t: f64, rate: f64) -> f32 {
    let turns = t * rate / PERIOD as f64;
    let whole = turns as i64 as f64;
    ((turns - whole + 1.) * PERIOD as f64) as f32 % PERIOD as f32
}
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (floor(x), floor(y));
    let (fx, fy) = (smooth(x - ix), smooth(y - iy));
    let corner = |dx: i32, dy: i32| patch(ix as i32 + dx, iy as i32 + dy, seed);
    lerp(
        lerp(corner(0, 0), corner(1, 0), fx),
        lerp(corner(0, 1), corner(1, 1), fx),
        fy,
    )
}
/// Normalised position of cell `i` of `n`.
fn at(i: usize, n: usize) -> f32 {
    if n > 1 {
        i as f32 / (n - 1) as f32
    } else {
        0.5
    }
}
/// Neighbouring cells and blend factor for normalised position `p` on `n` cells.
fn cells(p: f32, n: usize) -> (usize, usize, f32) {
    let f = p * (n - 1) as f32;
    let i = f as usize;
    (i, (i + 1).min(n - 1), f - i as f32)
}

#[no_mangle]
pub extern "C" fn set_param(index: i32, value: f64) {
    if !(0..9).contains(&index) || !value.is_finite() {
        return;
    }
    let i = index as usize;
    unsafe {
        if i < 3 {
            let (lo, hi) = if i == 0 { (0.1, 3.) } else { (0., 1.) };
            PARAMS[i] = (value as f32).clamp(lo, hi);
        } else {
            // Colours arrive as the number 0xRRGGBB.
            let rgb = value.clamp(0., 16777215.) as u32;
            COLORS[i - 3] = [rgb >> 16, rgb >> 8, rgb].map(|c| (c & 255) as f32 / 255.);
        }
    }
}

unsafe fn clouds(t: f64, gw: usize, gh: usize) {
    let pull = (drifted(t, -0.22), drifted(t, 0.32));
    let drift = CLOUDS
        .each_ref()
        .map(|l| (drifted(t, l.drift.0), drifted(t, l.drift.1)));
    for gy in 0..gh {
        for gx in 0..gw {
            let x = at(gx, gw) * ASPECT;
            let y = at(gy, gh);
            // One slow noise bends every cloud, which turns blobs into wisps.
            let bend = noise(x * 2.3 + pull.0, y * 2.3 + pull.1, 11) - 0.5;
            let mut cell = [0.2, 1., 0., 0.];
            for (i, l) in CLOUDS.iter().enumerate() {
                let side = if i % 2 == 0 { bend } else { -bend } * 0.8;
                let level = noise(
                    (x + side) * l.scale + drift[i].0,
                    (y - side * 0.7) * l.scale + drift[i].1,
                    101 + i as u32 * 57,
                );
                let cover = smooth(sat((level - l.from) * l.slope)) * l.strength;
                cell[l.value] = lerp(cell[l.value], l.to, cover);
            }
            CLOUD[gy * gw + gx] = cell;
        }
    }
}

/// Patches of the finest layer across the canvas, with one to spare on each side.
const ACROSS: usize = 40;

/// The fine layers. Their patches keep to straight rows and columns, so most of
/// the noise is shared between cells; that is what makes this many affordable.
unsafe fn fine(t: f64, gw: usize, gh: usize) {
    for (i, l) in FINE.iter().enumerate() {
        let seed = 977 + i as u32 * 131;
        let (left, top) = (drifted(t, l.drift.0), drifted(t, l.drift.1));
        let first = left as i32;
        let columns: [(usize, f32); FIELD_W] = core::array::from_fn(|gx| {
            let x = at(gx.min(gw - 1), gw) * ASPECT * l.scale + left - first as f32;
            (x as usize, smooth(x - x as usize as f32))
        });
        let wide = (columns[gw - 1].0 + 2).min(ACROSS);
        let mut rows = [[0.; ACROSS]; 2];
        let mut loaded = i32::MIN;
        for gy in 0..gh {
            let y = at(gy, gh) * l.scale + top;
            let iy = y as i32;
            if iy != loaded {
                for (row, values) in rows.iter_mut().enumerate() {
                    for (x, value) in values[..wide].iter_mut().enumerate() {
                        let level = patch(first + x as i32, iy + row as i32, seed);
                        *value = smooth(sat((level - l.from) * l.slope)) * l.strength;
                    }
                }
                loaded = iy;
            }
            let fy = smooth(y - iy as f32);
            let mut line = [0.; ACROSS];
            for x in 0..wide {
                line[x] = lerp(rows[0][x], rows[1][x], fy);
            }
            for (cell, &(x, fx)) in SMOKE[gy * gw..][..gw].iter_mut().zip(&columns) {
                let cover = lerp(line[x % ACROSS], line[(x + 1) % ACROSS], fx);
                let value = &mut cell[l.value % 5];
                *value += (l.to - *value) * cover;
            }
        }
    }
}

/// Columns `cells` blends for every x, so inner loops need no division.
fn columns<const N: usize>(from: usize, to: usize) -> [(usize, usize, f32); N] {
    let mut out = [(0, 0, 0.); N];
    for (x, column) in out.iter_mut().take(to).enumerate() {
        *column = cells(at(x, to), from);
    }
    out
}

/// Bilinear upscale of the clouds.
fn spread(
    from: &[[f32; 4]],
    (sw, sh): (usize, usize),
    to: &mut [[f32; 5]],
    (gw, gh): (usize, usize),
) {
    let columns: [_; FIELD_W] = columns(sw, gw);
    let mut row = [[0.; 4]; CLOUD_W];
    for gy in 0..gh {
        let (y0, y1, fy) = cells(at(gy, gh), sh);
        let (above, below) = (&from[y0 * sw..][..sw], &from[y1 * sw..][..sw]);
        for ((cell, a), b) in row.iter_mut().zip(above).zip(below) {
            for j in 0..4 {
                cell[j] = lerp(a[j], b[j], fy);
            }
        }
        for (cell, &(x0, x1, fx)) in to[gy * gw..][..gw].iter_mut().zip(&columns) {
            let (a, b) = (&row[x0 % CLOUD_W], &row[x1 % CLOUD_W]);
            cell[PALE] = 0.;
            for j in 0..4 {
                cell[j] = lerp(a[j], b[j], fx);
            }
        }
    }
}

/// Thin rings of even width that grow slowly, each drifting its own way.
unsafe fn rings(colors: &[[f32; 3]; 6], t: f64, gw: usize, gh: usize, balance: f32) {
    // Where both show, the rings leave room for the smoke.
    let shown = 0.55 * sat(balance * 2.) + 0.35 * sat(balance * 2. - 1.);
    if shown == 0. {
        return;
    }
    // The two extra colours belong to the smoke, and pass to the rings without it.
    let own = sat(balance * 2. - 1.);
    let step = ASPECT / (gw.max(2) - 1) as f32;
    let left = if gw == 1 { ASPECT * 0.5 } else { 0. };
    for i in 0..RINGS {
        let clock = t / LIFE as f64 + i as f64 / RINGS as f64;
        let event = clock as u64;
        let age = (clock - event as f64) as f32;
        let seed = (event as u32).wrapping_mul(977).wrapping_add(i * 71);
        let pick = |n: u32| hash(seed.wrapping_add(n * 7919));
        let seconds = age * LIFE;
        let radius = GROWTH * seconds * lerp(0.85, 1.15, pick(1));
        let cx = pick(2) * ASPECT + seconds * lerp(-0.03, 0.05, pick(3));
        let cy = lerp(-0.4, 0.9, pick(4)) + seconds * lerp(0.01, 0.045, pick(5));
        // Half the width; never thinner than one cell, or it would flicker.
        let half = lerp(0.6, 1.1, pick(6)) / FIELD_H as f32;
        let strength = sat(seconds) * sat((1. - age) * 8.) * shown;
        let color = match i % 3 {
            0 => colors[2],
            extra => {
                core::array::from_fn(|j| lerp(colors[2][j], colors[2 + extra as usize][j], own))
            }
        };
        let (outer, inner) = (radius + half + step, (radius - half - step).max(0.));
        for gy in 0..gh {
            let dy = at(gy, gh) - cy;
            let reach = outer * outer - dy * dy;
            if reach <= 0. {
                continue;
            }
            let reach = sqrt(reach);
            let hole = sqrt(inner * inner - dy * dy);
            // The left and the right part of the ring in this row.
            let column = |x: f32| ((x - left) / step + 1.).clamp(0., gw as f32) as usize;
            let from = [column(cx - reach), column(cx + hole)];
            let to = [column(cx - hole), column(cx + reach)];
            let parts = if hole <= step { 1 } else { 2 };
            for part in 0..parts {
                let end = if parts == 1 { to[1] } else { to[part] };
                for gx in from[part]..end {
                    let dx = gx as f32 * step + left - cx;
                    let off = sqrt(dx * dx + dy * dy) - radius;
                    let off = if off < 0. { -off } else { off };
                    let cover = sat((half - off) / step + 0.5) * strength;
                    let cell = &mut FIELD[(gy * gw + gx) % (FIELD_W * FIELD_H)];
                    for j in 0..3 {
                        cell[j] = lerp(cell[j], color[j], cover);
                    }
                }
            }
        }
    }
}

/// Turns the smoke into colours. Towards the ring side it gives way to an even
/// background in the deep colour.
unsafe fn shade(colors: &[[f32; 3]; 6], cells: usize, balance: f32) {
    let even = sat(balance * 2. - 1.);
    for (out, smoke) in FIELD[..cells].iter_mut().zip(&*core::ptr::addr_of!(SMOKE)) {
        let [purple, light, first, second, pale] = *smoke;
        // Even the darkest patch keeps a glow, as smoke does.
        let light = 0.06 + 0.94 * light;
        let (from, to, f) = if purple < 0.5 {
            (&colors[0], &colors[1], purple * 2.)
        } else {
            (&colors[1], &colors[2], purple * 2. - 1.)
        };
        // Steep edges keep the extra colours clean instead of mixing them with purple.
        let [first, second] = [first, second].map(|v| smooth(sat(v * 2.5 - 1.)));
        // Dimmed gold looks brown and gets lost, so it stays lighter than the rest.
        let light = light + (1. - light) * 0.4 * first;
        for j in 0..3 {
            let c = lerp(from[j], to[j], f);
            let c = lerp(lerp(c, colors[4][j], second), colors[3][j], first);
            out[j] = lerp(lerp(c * light, colors[5][j], pale), colors[0][j], even);
        }
    }
}

#[no_mangle]
pub extern "C" fn render(time: f64, width: i32, height: i32) -> i32 {
    if !time.is_finite() || time < 0. || width <= 0 || height <= 0 || width > 128 || height > 64 {
        return -1;
    }
    let (w, h) = (width as usize, height as usize);
    let (gw, gh) = (w.min(FIELD_W), h.min(FIELD_H));
    let (cw, ch) = (w.min(CLOUD_W), h.min(CLOUD_H));
    unsafe {
        let [speed, brightness, balance] = PARAMS;
        // Start inside the pattern: at time 0 every noise layer would sit on its grid.
        let t = time * speed as f64 + 20.;
        clouds(t, cw, ch);
        spread(
            &*core::ptr::addr_of!(CLOUD),
            (cw, ch),
            &mut *core::ptr::addr_of_mut!(SMOKE),
            (gw, gh),
        );
        fine(t, gw, gh);
        // Finished colours from here on, so the frame loop only has to blend.
        let colors = COLORS.map(|c| c.map(|v| v * brightness * 255.));
        shade(&colors, gw * gh, balance);
        rings(&colors, t, gw, gh, balance);
        // Only the frame loop runs over all 8192 pixels, so it stays minimal.
        let columns: [_; 128] = columns(gw, w);
        let mut row = [[0.; 3]; FIELD_W];
        let mut out = core::ptr::addr_of_mut!(FRAME) as *mut u8;
        for y in 0..h {
            let (y0, y1, fy) = cells(at(y, h), gh);
            for (x, cell) in row[..gw].iter_mut().enumerate() {
                let (a, b) = (FIELD[y0 * gw + x], FIELD[y1 * gw + x]);
                *cell = [
                    lerp(a[0], b[0], fy),
                    lerp(a[1], b[1], fy),
                    lerp(a[2], b[2], fy),
                ];
            }
            for &(x0, x1, fx) in &columns[..w] {
                let (a, b) = (row[x0 % FIELD_W], row[x1 % FIELD_W]);
                for j in 0..3 {
                    *out = lerp(a[j], b[j], fx) as u8;
                    out = out.add(1);
                }
            }
        }
        core::ptr::addr_of_mut!(FRAME) as i32
    }
}
