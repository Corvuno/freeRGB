//! Frames supplied by other programs (`frames.push`).
//!
//! Only the newest frame per target is kept and every frame expires, so a
//! program that stops or crashes hands the lighting back to the running effect.

use freergb_core::{Canvas, Frame, LedLayout, Orientation, Region, Rgb};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const DEFAULT_HOLD_MS: u64 = 1000;
pub const MIN_HOLD_MS: u64 = 50;
pub const MAX_HOLD_MS: u64 = 10_000;
pub const MAX_CANVAS_WIDTH: usize = 160;
pub const MAX_CANVAS_HEIGHT: usize = 100;

#[derive(Default)]
pub struct External {
    canvas: Option<(Canvas, Instant)>,
    devices: BTreeMap<String, (Frame, Instant)>,
}

impl External {
    /// Drops expired frames.
    pub fn expire(&mut self, now: Instant) {
        if self.canvas.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.canvas = None;
        }
        self.devices.retain(|_, (_, until)| now < *until);
    }

    /// The external frame for one device, if any. A frame for the device itself
    /// wins over the shared canvas.
    pub fn frame(
        &self,
        id: &str,
        layout: &LedLayout,
        region: Region,
        orientation: Orientation,
    ) -> Option<Frame> {
        match self.devices.get(id) {
            Some((frame, _)) if frame.colors().len() == layout.len() => Some(frame.clone()),
            _ => self
                .canvas
                .as_ref()
                .map(|(canvas, _)| canvas.sample_layout_oriented(layout, region, orientation)),
        }
    }

    pub fn set_device(&mut self, id: String, frame: Frame, until: Instant) {
        self.devices.insert(id, (frame, until));
    }

    pub fn set_canvas(&mut self, canvas: Canvas, until: Instant) {
        self.canvas = Some((canvas, until));
    }

    /// Ends the override of one device, or all of them. Returns how many ended.
    pub fn release(&mut self, device: Option<&str>) -> usize {
        match device {
            Some(id) => usize::from(self.devices.remove(id).is_some()),
            None => {
                let n = self.devices.len() + usize::from(self.canvas.is_some());
                self.devices.clear();
                self.canvas = None;
                n
            }
        }
    }
}

/// Colours as `rrggbbrrggbb…`.
pub fn encode_pixels(colors: &[Rgb]) -> String {
    use std::fmt::Write;
    colors
        .iter()
        .fold(String::with_capacity(colors.len() * 6), |mut out, c| {
            let _ = write!(out, "{:02x}{:02x}{:02x}", c.r, c.g, c.b);
            out
        })
}

fn decode_pixels(value: &Value, count: usize) -> Result<Vec<Rgb>, String> {
    let text = value.as_str().ok_or("pixels must be a hex string")?;
    if text.len() != count * 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "pixels must be exactly {count} colours as rrggbb ({} hex digits)",
            count * 6
        ));
    }
    let byte = |i: usize| u8::from_str_radix(&text[i..i + 2], 16).map_err(|e| e.to_string());
    (0..count)
        .map(|n| Ok(Rgb::new(byte(n * 6)?, byte(n * 6 + 2)?, byte(n * 6 + 4)?)))
        .collect()
}

/// A validated `frames.push` request.
pub enum Push {
    Device {
        id: String,
        pixels: Value,
        hold: Duration,
    },
    Canvas {
        canvas: Canvas,
        hold: Duration,
    },
}

/// Checks everything that does not depend on the connected devices, so the
/// engine lock is not held while a large canvas is decoded.
pub fn parse(params: &Value) -> Result<Push, String> {
    let hold_ms = match &params["hold_ms"] {
        Value::Null => DEFAULT_HOLD_MS,
        v => v
            .as_u64()
            .filter(|ms| (MIN_HOLD_MS..=MAX_HOLD_MS).contains(ms))
            .ok_or(format!("hold_ms must be {MIN_HOLD_MS}..{MAX_HOLD_MS}"))?,
    };
    let hold = Duration::from_millis(hold_ms);
    match (&params["device"], &params["canvas"]) {
        (Value::String(id), Value::Null) => Ok(Push::Device {
            id: id.clone(),
            pixels: params["pixels"].clone(),
            hold,
        }),
        (Value::Null, size @ Value::Object(_)) => {
            let side = |key: &str, max: usize| {
                size[key]
                    .as_u64()
                    .filter(|v| (1..=max as u64).contains(v))
                    .map(|v| v as usize)
                    .ok_or(format!("canvas.{key} must be 1..{max}"))
            };
            let width = side("width", MAX_CANVAS_WIDTH)?;
            let height = side("height", MAX_CANVAS_HEIGHT)?;
            let colors = decode_pixels(&params["pixels"], width * height)?;
            let mut canvas = Canvas::new(width, height);
            for (i, color) in colors.into_iter().enumerate() {
                canvas.set(i % width, i / width, color);
            }
            Ok(Push::Canvas { canvas, hold })
        }
        _ => Err("give either device (id) or canvas ({width,height})".into()),
    }
}

/// Decodes the pixels of a device push once its LED count is known.
pub fn device_frame(pixels: &Value, leds: usize) -> Result<Frame, String> {
    decode_pixels(pixels, leds).map(Frame::from_colors)
}

/// Limits, reported by `events.subscribe` so clients need not hard-code them.
pub fn limits() -> Value {
    json!({
        "max_canvas": {"width": MAX_CANVAS_WIDTH, "height": MAX_CANVAS_HEIGHT},
        "hold_ms": {"min": MIN_HOLD_MS, "max": MAX_HOLD_MS, "default": DEFAULT_HOLD_MS},
    })
}
