//! API-v2 examples, one per input: sound, screen and temperatures.
//! The host writes each declared input into the exported buffer before every
//! frame. There are still no imports, no allocator and no state between frames.
#![no_std]
#![allow(unexpected_cfgs, dead_code)]
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
const TAU: f32 = core::f32::consts::TAU;
const FIELD_W: usize = 32;
const FIELD_H: usize = 16;
type Color = [f32; 3];

static mut FRAME: [u8; 128 * 64 * 3] = [0; 128 * 64 * 3];
static mut FIELD: [Color; FIELD_W * FIELD_H] = [[0.; 3]; FIELD_W * FIELD_H];
static mut PARAMS: [f32; 4] = [0.; 4];

/// Available (0 or 1), loudness, then eight bands from bass to treble, all 0..=1.
#[cfg(effect = "klangbild")]
static mut AUDIO: [f32; 10] = [0.; 10];
#[cfg(effect = "klangbild")]
#[no_mangle]
pub extern "C" fn audio_input() -> i32 {
    addr_of_mut!(AUDIO) as i32
}

/// Available (0 or 1), width, height, unused, then packed RGB rows.
#[cfg(effect = "bildfluss")]
static mut SCREEN: [u8; 4 + 64 * 36 * 3] = [0; 4 + 64 * 36 * 3];
#[cfg(effect = "bildfluss")]
#[no_mangle]
pub extern "C" fn screen_input() -> i32 {
    addr_of_mut!(SCREEN) as i32
}

/// Hottest processor, graphics card, coolant and drive in °C; NaN if unknown.
#[cfg(effect = "temperaturlicht")]
static mut SENSORS: [f32; 4] = [f32::NAN; 4];
#[cfg(effect = "temperaturlicht")]
#[no_mangle]
pub extern "C" fn sensor_input() -> i32 {
    addr_of_mut!(SENSORS) as i32
}

fn floor(x: f32) -> f32 {
    let i = x as i32 as f32;
    if i > x {
        i - 1.
    } else {
        i
    }
}
fn fract(x: f32) -> f32 {
    x - floor(x)
}
fn sat(x: f32) -> f32 {
    x.clamp(0., 1.)
}
/// Sine of a full turn, 0..1 -> 0..1..0..-1..0.
fn wave(x: f32) -> f32 {
    let a = (fract(x + 0.5) - 0.5) * TAU;
    let b = 1.273_239_5 * a - 0.405_284_73 * a * a.abs();
    0.225 * (b * b.abs() - b) + b
}
fn mix(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}
fn blend(a: Color, b: Color, f: f32) -> Color {
    [mix(a[0], b[0], f), mix(a[1], b[1], f), mix(a[2], b[2], f)]
}
fn scale(c: Color, f: f32) -> Color {
    [c[0] * f, c[1] * f, c[2] * f]
}
fn hue(h: f32) -> Color {
    let h = fract(h) * 6.;
    [
        sat((h - 3.).abs() - 1.),
        sat(2. - (h - 2.).abs()),
        sat(2. - (h - 4.).abs()),
    ]
}
/// Shown while the input is missing: dim and slow, clearly not a reaction.
fn idle(time: f32, u: f32) -> Color {
    let light = 0.10 + 0.06 * wave(time * 0.2 + u * 0.5);
    [light * 0.6, light * 0.7, light]
}

/// Bars per band, bass left; the bass also lights the background.
#[cfg(effect = "klangbild")]
fn prepare(time: f32, flat: bool) {
    let audio = unsafe { *addr_of!(AUDIO) };
    let [_, sensitivity, base, glow] = unsafe { *addr_of!(PARAMS) };
    let gain = |v: f32| {
        let v = sat(v * sensitivity);
        v * (2. - v)
    };
    let bass = gain(audio[2].max(audio[3]));
    fill(|u, v| {
        if audio[0] < 0.5 {
            return idle(time, u);
        }
        // Blend neighbouring bands so that wide strips show no hard steps.
        let position = (u * 8. - 0.5).clamp(0., 7.);
        let band = (position as usize).min(6);
        let energy = gain(mix(audio[2 + band], audio[3 + band], position - band as f32));
        // A strip has no height, so there the band lights up as a whole.
        let bar = if flat {
            energy
        } else {
            sat((energy - (1. - v)) * 8. + 0.5) * sat(energy * 20.)
        };
        let back = scale(hue(base), 0.35 * glow * bass);
        blend(back, hue(base + u * 0.45), bar)
    });
}

/// The screen picture, softened, with slowly wandering light.
#[cfg(effect = "bildfluss")]
fn prepare(time: f32, _flat: bool) {
    let screen = unsafe { &*addr_of!(SCREEN) };
    let [_, saturation, softness, motion] = unsafe { *addr_of!(PARAMS) };
    let (width, height) = (screen[1] as usize, screen[2] as usize);
    let available = screen[0] == 1 && (1..=64).contains(&width) && (1..=36).contains(&height);
    let pixel = |x: f32, y: f32| -> Color {
        let x = ((sat(x) * width as f32) as usize).min(width - 1);
        let y = ((sat(y) * height as f32) as usize).min(height - 1);
        let i = 4 + (y * width + x) * 3;
        [screen[i] as f32, screen[i + 1] as f32, screen[i + 2] as f32]
    };
    let spread = 0.02 + softness * 0.18;
    fill(|u, v| {
        if !available {
            return idle(time, u);
        }
        let mut sum = scale(pixel(u, v), 2.);
        for (dx, dy) in [
            (-1., 0.),
            (1., 0.),
            (0., -1.),
            (0., 1.),
            (-0.7, -0.7),
            (0.7, -0.7),
            (-0.7, 0.7),
            (0.7, 0.7),
        ] {
            let p = pixel(u + dx * spread, v + dy * spread);
            sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
        }
        let c = scale(sum, 1. / 2550.);
        let grey = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
        let light = 1. - motion * (0.25 + 0.25 * wave(u + v * 0.4 - time * 0.15));
        scale(blend([grey; 3], c, saturation), light)
    });
}

/// Blue when cool, over green and yellow to red when hot; heat also pulses faster.
#[cfg(effect = "temperaturlicht")]
fn prepare(time: f32, _flat: bool) {
    let sensors = unsafe { *addr_of!(SENSORS) };
    let [_, source, cold, hot] = unsafe { *addr_of!(PARAMS) };
    let value = sensors[(source as usize).min(3)];
    let heat = sat((value - cold) / (hot - cold).max(1.));
    fill(|u, v| {
        if value.is_nan() {
            return idle(time, u);
        }
        // Whole steps of speed keep the phase continuous while the heat changes.
        let slow = wave(u * 0.5 + v * 0.2 - time * 0.12);
        let fast = wave(u * 1.5 - time * 0.9);
        let light = 0.82 + 0.18 * mix(slow, fast, heat * heat);
        scale(hue(0.62 * (1. - heat) + 0.02 * slow * (1. - heat)), light)
    });
}

fn fill(mut color: impl FnMut(f32, f32) -> Color) {
    for y in 0..FIELD_H {
        for x in 0..FIELD_W {
            let u = (x as f32 + 0.5) / FIELD_W as f32;
            let v = (y as f32 + 0.5) / FIELD_H as f32;
            unsafe { (*addr_of_mut!(FIELD))[y * FIELD_W + x] = color(u, v) };
        }
    }
}

#[no_mangle]
pub extern "C" fn set_param(index: i32, value: f64) {
    if (0..4).contains(&index) && value.is_finite() {
        unsafe { (*addr_of_mut!(PARAMS))[index as usize] = value as f32 };
    }
}

#[no_mangle]
pub extern "C" fn render(time: f64, width: i32, height: i32) -> i32 {
    if !(1..=128).contains(&width) || !(1..=64).contains(&height) || !(time >= 0. && time < 1e12) {
        return -1;
    }
    let (w, h) = (width as usize, height as usize);
    // Keeps f32 precision after days; 20000 s is a whole number of all periods used here.
    let time = (time - (time / 20_000.) as i64 as f64 * 20_000.) as f32;
    prepare(time, w == 1 || h == 1);
    let brightness = unsafe { (*addr_of!(PARAMS))[0] };
    let field = unsafe { &*addr_of!(FIELD) };
    let frame = unsafe { &mut *addr_of_mut!(FRAME) };
    for y in 0..h {
        for x in 0..w {
            // A vertical strip uses its length as the long axis.
            let (u, v) = if w == 1 && h > 1 {
                ((y as f32 + 0.5) / h as f32, 0.5)
            } else {
                ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
            };
            let fx = (u * FIELD_W as f32 - 0.5).clamp(0., FIELD_W as f32 - 1.001);
            let fy = (v * FIELD_H as f32 - 0.5).clamp(0., FIELD_H as f32 - 1.001);
            let (ix, iy) = (fx as usize, fy as usize);
            let at = iy * FIELD_W + ix;
            let top = blend(field[at], field[at + 1], fx - ix as f32);
            let low = blend(field[at + FIELD_W], field[at + FIELD_W + 1], fx - ix as f32);
            let c = blend(top, low, fy - iy as f32);
            let i = (y * w + x) * 3;
            for k in 0..3 {
                frame[i + k] = (sat(c[k]) * brightness * 255. + 0.5) as u8;
            }
        }
    }
    addr_of_mut!(FRAME) as i32
}
