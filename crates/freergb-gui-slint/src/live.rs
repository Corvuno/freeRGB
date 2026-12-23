//! The service's event stream: the colours the devices really show, and an
//! early refresh when lighting or devices change. Without it, for example
//! with an older service, the window keeps polling and simulates the preview.

use crate::ctx;
use freergb_client::ClientError;
use freergb_core::Rgb;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Colours per device id, one per LED in layout order, brightness included.
pub type Frames = BTreeMap<String, Vec<Rgb>>;

const FRAME_RATE: u32 = 20;
/// How quickly the stream reacts to a hidden window or another page.
const TICK: Duration = Duration::from_millis(250);

static FRAMES: Mutex<Frames> = Mutex::new(BTreeMap::new());
static WANTED: AtomicBool = AtomicBool::new(false);

pub fn frames() -> MutexGuard<'static, Frames> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a visible page shows the devices' colours.
pub fn want_frames(wanted: bool) {
    WANTED.store(wanted, Ordering::Relaxed);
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
    let follow = move || loop {
        frames().clear();
        if ctx::hidden() {
            std::thread::sleep(TICK);
            continue;
        }
        let wanted = WANTED.load(Ordering::Relaxed);
        let topics: &[&str] = if wanted {
            &["lighting", "devices", "frames"]
        } else {
            &["lighting", "devices"]
        };
        let mut stream = match freergb_client::subscribe(topics, Some(FRAME_RATE)) {
            Ok(stream) => stream,
            Err(error) => {
                // An answer means that this service has no free or no stream at all.
                let answered = matches!(error, ClientError::Rpc { .. });
                std::thread::sleep(Duration::from_secs(if answered { 30 } else { 2 }));
                continue;
            }
        };
        while !ctx::hidden() && WANTED.load(Ordering::Relaxed) == wanted {
            match stream.next_event(TICK) {
                Ok(None) => {}
                Ok(Some((topic, data))) if topic == "frames" => apply(&mut frames(), &data),
                Ok(Some(_)) => {
                    if changed.send(()).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    frames().clear();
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
