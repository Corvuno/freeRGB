//! Poison (API 1): drifting violet smoke with magenta ripples spreading through it.
//! An original effect. No allocator, imports, OS state or frame-count-dependent
//! randomness: every frame is a pure function of time and parameters.
#![no_std]
use core::panic::PanicInfo;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

/// Smoke is soft, so it needs few cells. Ripples need twice the resolution.
const SMOKE_W: usize = 32;
const SMOKE_H: usize = 16;
const FIELD_W: usize = 64;
const FIELD_H: usize = 32;
/// Width of the daemon canvas (320 x 200) in canvas heights, so ripples stay round.
const ASPECT: f32 = 1.6;
const RIPPLES: u32 = 7;
/// Seconds between the birth and the end of one ripple.
const LIFE: f32 = 4.5;
/// Final ripple radius in canvas heights.
const REACH: f32 = 0.62;

static mut FRAME: [u8; 128 * 64 * 3] = [0; 128 * 64 * 3];
/// Per cell: density and hue mix (0 indigo, 1 violet).
static mut SMOKE: [[f32; 2]; SMOKE_W * SMOKE_H] = [[0.; 2]; SMOKE_W * SMOKE_H];
static mut FIELD: [[f32; 3]; FIELD_W * FIELD_H] = [[0.; 3]; FIELD_W * FIELD_H];
/// The smoke at field resolution.
static mut HAZE: [[f32; 2]; FIELD_W * FIELD_H] = [[0.; 2]; FIELD_W * FIELD_H];
/// Ripple light per field cell, and how much of it is magenta. Overlaps add up.
static mut LIGHT: [[f32; 2]; FIELD_W * FIELD_H] = [[0.; 2]; FIELD_W * FIELD_H];
static mut PARAMS: [f32; 3] = [1., 0.8, 0.5];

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
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (floor(x), floor(y));
    let (fx, fy) = (smooth(x - ix), smooth(y - iy));
    let corner = |dx: i32, dy: i32| {
        let cx = (ix as i32 + dx) as u32;
        let cy = (iy as i32 + dy) as u32;
        hash(
            cx.wrapping_mul(0x1f1f)
                .wrapping_add(cy.wrapping_mul(0x3d4d51))
                .wrapping_add(seed),
        )
    };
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
    if !(0..3).contains(&index) || !value.is_finite() {
        return;
    }
    let i = index as usize;
    let (lo, hi) = if i == 0 { (0.1, 3.) } else { (0., 1.) };
    unsafe {
        PARAMS[i] = (value as f32).clamp(lo, hi);
    }
}

unsafe fn smoke(t: f32, gw: usize, gh: usize) {
    for gy in 0..gh {
        for gx in 0..gw {
            let x = at(gx, gw) * ASPECT;
            let y = at(gy, gh);
            // One slow noise bends the others, which turns blobs into wisps.
            let bend = noise(x * 1.7 - t * 0.11, y * 1.7 + t * 0.16, 11) - 0.5;
            let (bx, by) = (x + bend * 0.8, y - bend * 0.6);
            let density = 0.68 * noise(bx * 2.7 - t * 0.22, by * 2.7 + t * 0.34, 101)
                + 0.32 * noise(bx * 5.6 - t * 0.41, by * 5.6 + t * 0.58, 157);
            let hue = noise(bx * 2.2 + t * 0.19, by * 2.2 + t * 0.27, 211);
            SMOKE[gy * gw + gx] = [
                smooth(sat(density * 1.9 - 0.45)),
                smooth(sat(hue * 1.6 - 0.3)),
            ];
        }
    }
}

/// Bilinear upscale of the smoke to the field.
unsafe fn spread(sw: usize, sh: usize, gw: usize, gh: usize) {
    for gy in 0..gh {
        let (y0, y1, fy) = cells(at(gy, gh), sh);
        for gx in 0..gw {
            let (x0, x1, fx) = cells(at(gx, gw), sw);
            let (a, b) = (SMOKE[y0 * sw + x0], SMOKE[y0 * sw + x1]);
            let (c, d) = (SMOKE[y1 * sw + x0], SMOKE[y1 * sw + x1]);
            let mix = |j: usize| lerp(lerp(a[j], b[j], fx), lerp(c[j], d[j], fx), fy);
            HAZE[gy * gw + gx] = [mix(0), mix(1)];
        }
    }
}

unsafe fn ripples(t: f32, gw: usize, gh: usize) {
    LIGHT = [[0.; 2]; FIELD_W * FIELD_H];
    for i in 0..RIPPLES {
        let clock = t / LIFE + i as f32 / RIPPLES as f32;
        let event = floor(clock);
        let age = clock - event;
        let seed = (event as u32).wrapping_mul(977).wrapping_add(i * 71);
        // The source is carried along by the smoke while its ripple grows.
        let cx = hash(seed) * ASPECT + age * 0.10;
        let cy = hash(seed.wrapping_add(1)) - age * 0.14;
        let reach = REACH * lerp(0.7, 1.15, hash(seed.wrapping_add(2)));
        let radius = reach * age * (1.5 - 0.5 * age);
        let strength = sat(age * 8.) * (1. - age) * (1.6 - 0.6 * age);
        let pink = hash(seed.wrapping_add(3));
        let tail = 0.10 + 0.16 * age;
        const EDGE: f32 = 0.05;
        const BEND: f32 = 0.09;
        let outer = radius + EDGE + BEND * 0.5;
        for gy in 0..gh {
            let y = at(gy, gh);
            let dy = y - cy;
            if dy * dy > outer * outer {
                continue;
            }
            for gx in 0..gw {
                let x = at(gx, gw);
                let dx = x * ASPECT - cx;
                let square = dx * dx + dy * dy;
                if square > outer * outer {
                    continue;
                }
                let i = gy * gw + gx;
                let bend = HAZE[i][0] - 0.5;
                let d = sqrt(square) + bend * BEND * sat(age * 3.) - radius;
                // Crisp towards the outside, a soft wake towards the source.
                let l = sat(1. - if d > 0. { d / EDGE } else { -d / tail });
                let l = l * l * strength;
                LIGHT[i][0] += l;
                LIGHT[i][1] += l * pink;
            }
        }
    }
}

fn shade(smoke: [f32; 2], light: [f32; 2], balance: f32) -> [f32; 3] {
    // 0 is smoke only, 0.5 both in full, 1 ripples on an almost dark background.
    let haze = 1. - 0.28 * sat(balance * 2.) - 0.62 * sat(balance * 2. - 1.);
    let glow = haze * (0.22 + 0.78 * smoke[0]);
    let pink = light[1] / (light[0] + 0.001);
    let light = light[0] * sat(balance * 2.);
    let ring = sat(light * 1.3);
    // Where ripples cross, the light turns towards a hot pink.
    let hot = sat(light - 0.7);
    [
        lerp(
            lerp(0.05, 0.36, smoke[1]) * glow,
            lerp(0.34, 0.92, pink),
            ring,
        ),
        lerp(0.01 * glow, 0.03, ring) + 0.3 * hot,
        lerp(lerp(0.95, 0.9, smoke[1]) * glow, lerp(1., 0.72, pink), ring),
    ]
}

#[no_mangle]
pub extern "C" fn render(time: f64, width: i32, height: i32) -> i32 {
    if !time.is_finite() || time < 0. || width <= 0 || height <= 0 || width > 128 || height > 64 {
        return -1;
    }
    let (w, h) = (width as usize, height as usize);
    let (gw, gh) = (w.min(FIELD_W), h.min(FIELD_H));
    let (sw, sh) = (w.min(SMOKE_W), h.min(SMOKE_H));
    unsafe {
        let [speed, brightness, balance] = PARAMS;
        // Start inside the pattern: at time 0 every noise layer would sit on its grid.
        let t = ((time * speed as f64 + 20.) % 65536.) as f32;
        smoke(t, sw, sh);
        spread(sw, sh, gw, gh);
        ripples(t, gw, gh);
        for i in 0..gw * gh {
            FIELD[i] = shade(HAZE[i], LIGHT[i], balance).map(|v| sat(v) * brightness * 255.);
        }
        // Only the frame loop runs over all 8192 pixels, so it stays minimal.
        let mut columns = [(0, 0, 0.); 128];
        for (x, column) in columns[..w].iter_mut().enumerate() {
            let (x0, x1, fx) = cells(at(x, w), gw);
            *column = (x0, x1, fx);
        }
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
