//! The service's event stream: the colours the devices really show, and an
//! early refresh when lighting or devices change. Without it, for example
//! with an older service, the window keeps polling and simulates the preview.

use crate::ctx;
use freergb_client::ClientError;
use freergb_core::{Canvas, Rgb};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Colours per device id, one per LED in layout order, brightness included.
pub type Frames = BTreeMap<String, Vec<Rgb>>;

const FRAME_RATE: u32 = 20;
/// How quickly the stream reacts to a hidden window or another page.
const TICK: Duration = Duration::from_millis(250);

static FRAMES: Mutex<Frames> = Mutex::new(BTreeMap::new());
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);
static WANTED: AtomicU8 = AtomicU8::new(0);

/// What a visible page shows of the lighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Nothing,
    /// The colours of each device.
    Devices,
    /// The effect that the devices take their colours from.
    Canvas,
}

/// The effect as the service draws it, which also runs installed effects.
pub struct Picture {
    pub main: Canvas,
    /// For keyboards, mice and headsets, when they show it differently.
    pub lively: Option<Canvas>,
}

impl Picture {
    pub fn lively(&self) -> &Canvas {
        self.lively.as_ref().unwrap_or(&self.main)
    }
}

pub fn picture() -> MutexGuard<'static, Option<Picture>> {
    PICTURE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads one `canvas` event.
fn read_picture(data: &Value) -> Option<Picture> {
    let side = |key: &str| usize::try_from(data[key].as_u64()?).ok();
    let (width, height) = (side("width")?, side("height")?);
    let canvas = |key: &str| {
        let pixels = decode(data[key].as_str()?)?;
        (width > 0 && Some(pixels.len()) == width.checked_mul(height)).then(|| {
            let mut canvas = Canvas::new(width, height);
            for (i, c) in pixels.into_iter().enumerate() {
                canvas.set(i % width, i / width, c);
            }
            canvas
        })
    };
    Some(Picture {
        main: canvas("main")?,
        lively: canvas("lively"),
    })
}

pub fn frames() -> MutexGuard<'static, Frames> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn want(show: Show) {
    WANTED.store(show as u8, Ordering::Relaxed);
}

fn decode(pixels: &str) -> Option<Vec<Rgb>> {
    let bytes = pixels.as_bytes();
    if !bytes.len().is_multiple_of(6) {
        return None;
    }
    let colour = |six: &[u8; 6]| {
        let v = u32::from_str_radix(std::str::from_utf8(six).ok()?, 16).ok()?;
        Some(Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
    };
    bytes.as_chunks().0.iter().map(colour).collect()
}

/// Applies one `frames` event; `null` marks a device that is gone.
fn apply(frames: &mut Frames, data: &Value) {
    for (id, pixels) in data.as_object().into_iter().flatten() {
        match pixels.as_str().and_then(decode) {
            Some(colours) => {
                frames.insert(id.clone(), colours);
            }
            None => {
                frames.remove(id);
            }
        }
    }
}

/// Follows the service in the background; `changed` wakes the state poller.
pub fn start(changed: Sender<()>) {
    // An older service does not know this topic.
    static NO_CANVAS: AtomicBool = AtomicBool::new(false);
    let follow = move || loop {
        frames().clear();
        *picture() = None;
        if ctx::hidden() {
            std::thread::sleep(TICK);
            continue;
        }
        let wanted = WANTED.load(Ordering::Relaxed);
        let canvas = wanted == Show::Canvas as u8 && !NO_CANVAS.load(Ordering::Relaxed);
        let topics: &[&str] = if wanted == Show::Devices as u8 {
            &["lighting", "devices", "frames"]
        } else if canvas {
            &["lighting", "devices", "canvas"]
        } else {
            &["lighting", "devices"]
        };
        let mut stream = match freergb_client::subscribe(topics, Some(FRAME_RATE)) {
            Ok(stream) => stream,
            Err(error) => {
                // An answer means that this service has no free or no stream at all.
                let answered = matches!(error, ClientError::Rpc { .. });
                if answered && canvas {
                    NO_CANVAS.store(true, Ordering::Relaxed);
                    continue;
                }
                std::thread::sleep(Duration::from_secs(if answered { 30 } else { 2 }));
                continue;
            }
        };
        while !ctx::hidden() && WANTED.load(Ordering::Relaxed) == wanted {
            match stream.next_event(TICK) {
                Ok(None) => {}
                Ok(Some((topic, data))) if topic == "frames" => apply(&mut frames(), &data),
                Ok(Some((topic, data))) if topic == "canvas" => *picture() = read_picture(&data),
                Ok(Some(_)) => {
                    if changed.send(()).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    frames().clear();
                    *picture() = None;
                    std::thread::sleep(Duration::from_secs(2));
                    break;
                }
            }
        }
    };
    // Without the thread the window still polls.
    let _ = std::thread::Builder::new()
        .name("api-events".into())
        .spawn(follow);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_picture_of_the_canvas_is_read_or_refused() {
        let event = |main: &str, lively: Value| json!({"width": 2, "height": 1, "main": main, "lively": lively});
        let both = read_picture(&event("ff000000ff00", json!("0000ff0000ff"))).unwrap();
        assert_eq!(both.main.get(1, 0), Some(Rgb::GREEN));
        assert_eq!(both.lively().get(0, 0), Some(Rgb::BLUE));
        let one = read_picture(&event("ff000000ff00", Value::Null)).unwrap();
        assert_eq!(one.lively().get(0, 0), Some(Rgb::RED));
        assert!(read_picture(&event("ff0000", Value::Null)).is_none());
    }

    #[test]
    fn frames_follow_changes_and_forget_lost_devices() {
        let mut frames = Frames::new();
        apply(&mut frames, &json!({"a": "ff000000ff00", "b": "0000ff"}));
        assert_eq!(frames["a"], [Rgb::RED, Rgb::GREEN]);
        apply(&mut frames, &json!({"b": null}));
        assert_eq!(frames.keys().collect::<Vec<_>>(), ["a"]);
        apply(&mut frames, &json!({"a": "nonsense"}));
        assert!(frames.is_empty(), "unreadable colours are not shown");
        assert_eq!(decode("é0000"), None);
    }
}
