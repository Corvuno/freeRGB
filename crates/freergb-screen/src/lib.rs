//! Screen capture for ambience effects.
//!
//! A background thread captures the chosen monitor or a part of it, box-filters
//! it down to a small [`ScreenFrame`] and publishes it. Windows uses DXGI
//! Desktop Duplication (frames arrive only when the picture changes) and falls
//! back to GDI screenshots; Linux uses `xcap` in a helper. Only the downscaled
//! frame leaves the thread; nothing is stored or sent anywhere. The daemon
//! runs the capture only while a screen effect is active.

use freergb_core::ScreenFrame;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_os = "linux"))]
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
#[cfg(not(target_os = "linux"))]
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", test))]
mod linux;
mod settings;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
pub use linux::run_helper as run_linux_helper;
pub use settings::{CaptureSettings, MonitorInfo};

/// Resolution of the published frame (16:9).
pub const FRAME_W: usize = 64;
pub const FRAME_H: usize = 36;

pub type ScreenHandle = Arc<Mutex<ScreenFrame>>;

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error("no monitor found")]
    NoMonitor,
    #[error("screen capture: {0}")]
    Capture(String),
}

/// Running screen capture. Dropping it stops the thread.
pub struct ScreenInput {
    frame: ScreenHandle,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    monitor_name: String,
    #[cfg(target_os = "linux")]
    capture_state: Arc<std::sync::atomic::AtomicU8>,
}

/// The monitor called `name`, else the primary one, else the first.
fn pick_monitor(name: Option<&str>) -> Result<xcap::Monitor, ScreenError> {
    let mut monitors = xcap::Monitor::all().map_err(|e| ScreenError::Capture(e.to_string()))?;
    let wanted = name.and_then(|name| {
        monitors
            .iter()
            .position(|m| m.name().is_ok_and(|n| n == name))
    });
    if name.is_some() && wanted.is_none() {
        tracing::warn!("chosen monitor not found, capturing the primary one");
    }
    let index = wanted
        .or_else(|| {
            monitors
                .iter()
                .position(|m| m.is_primary().unwrap_or(false))
        })
        .unwrap_or(0);
    if monitors.is_empty() {
        return Err(ScreenError::NoMonitor);
    }
    Ok(monitors.swap_remove(index))
}

/// Publishes a downscaled frame, without black bars if wanted. Returns whether
/// the picture changed.
fn publish(target: &ScreenHandle, frame: ScreenFrame, ignore_black_bars: bool) -> bool {
    let frame = if ignore_black_bars {
        frame.without_black_bars()
    } else {
        frame
    };
    let mut current = target.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *current != frame;
    *current = frame;
    changed
}

/// Slows polling capture down to [`IDLE_PERIOD`] while the picture stands still.
struct Pacer {
    period: std::time::Duration,
    still: u32,
}

const IDLE_PERIOD: std::time::Duration = std::time::Duration::from_millis(200);

impl Pacer {
    fn new(fps: u32) -> Self {
        Self {
            period: std::time::Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 60))),
            still: 0,
        }
    }

    /// Time from the start of this frame to the start of the next one.
    fn next(&mut self, changed: bool) -> std::time::Duration {
        self.still = if changed {
            0
        } else {
            self.still.saturating_add(1)
        };
        // About one second without any change.
        if u128::from(self.still) * self.period.as_millis() >= 1000 {
            self.period.max(IDLE_PERIOD)
        } else {
            self.period
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn screenshot(
    monitor: &xcap::Monitor,
    settings: &CaptureSettings,
) -> Result<ScreenFrame, ScreenError> {
    let error = |e: xcap::XCapError| ScreenError::Capture(e.to_string());
    let image = if settings.region == freergb_core::Region::FULL {
        monitor.capture_image()
    } else {
        let (x, y, w, h) = settings.pixels(
            monitor.width().map_err(error)?,
            monitor.height().map_err(error)?,
        );
        monitor.capture_region(x, y, w, h)
    }
    .map_err(error)?;
    let (w, h) = (image.width() as usize, image.height() as usize);
    Ok(ScreenFrame::downscale_rgba(
        image.as_raw(),
        w,
        h,
        FRAME_W,
        FRAME_H,
    ))
}

impl ScreenInput {
    /// Captures the primary monitor at up to `fps` frames per second.
    pub fn start_primary(fps: u32) -> Result<Self, ScreenError> {
        Self::start(&CaptureSettings {
            fps,
            ..CaptureSettings::default()
        })
    }

    /// Captures what `settings` describes.
    pub fn start(settings: &CaptureSettings) -> Result<Self, ScreenError> {
        #[cfg(target_os = "linux")]
        {
            linux::start(settings)
        }
        #[cfg(not(target_os = "linux"))]
        Self::start_native(settings.clone())
    }

    #[cfg(not(target_os = "linux"))]
    fn start_native(settings: CaptureSettings) -> Result<Self, ScreenError> {
        let frame: ScreenHandle = Arc::new(Mutex::new(ScreenFrame::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String, ScreenError>>();

        let (f, s) = (frame.clone(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                let monitor = match pick_monitor(settings.monitor.as_deref()) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let name = monitor.name().unwrap_or_else(|_| "monitor".into());
                // First capture decides whether capturing works at all.
                match screenshot(&monitor, &settings) {
                    Ok(first) => publish(&f, first, settings.ignore_black_bars),
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                tracing::info!(monitor = %name, "screen capture started");
                let _ = ready_tx.send(Ok(name));
                #[cfg(windows)]
                if let Err(error) = windows::duplicate(&monitor, &settings, &f, &s) {
                    tracing::warn!(%error, "desktop duplication unavailable, using screenshots");
                }
                let mut pacer = Pacer::new(settings.fps);
                let mut failures = 0u32;
                while !s.load(Ordering::SeqCst) {
                    let t0 = Instant::now();
                    let changed = match screenshot(&monitor, &settings) {
                        Ok(small) => {
                            failures = 0;
                            publish(&f, small, settings.ignore_black_bars)
                        }
                        Err(e) => {
                            failures += 1;
                            if failures == 1 || failures.is_multiple_of(100) {
                                tracing::warn!(error = %e, failures, "screen capture failed");
                            }
                            false
                        }
                    };
                    if let Some(rest) = pacer.next(changed).checked_sub(t0.elapsed()) {
                        std::thread::sleep(rest);
                    }
                }
                tracing::info!("screen capture stopped");
            })
            .map_err(|e| ScreenError::Capture(e.to_string()))?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(monitor_name)) => Ok(Self {
                frame,
                stop,
                handle: Some(handle),
                monitor_name,
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err(ScreenError::Capture("capture thread did not start".into()))
            }
        }
    }

    pub fn monitor_name(&self) -> &str {
        #[cfg(target_os = "linux")]
        match self.capture_state.load(Ordering::SeqCst) {
            0 => return "Waiting for screen capture / portal consent (up to 60s)",
            2 => return "Screen capture unavailable; switch to a non-screen effect, then back to retry",
            _ => {}
        }
        &self.monitor_name
    }

    pub fn frame(&self) -> ScreenFrame {
        self.frame.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn shared(&self) -> ScreenHandle {
        self.frame.clone()
    }
}

impl Drop for ScreenInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The monitors that can be captured.
pub fn monitors() -> Result<Vec<MonitorInfo>, ScreenError> {
    #[cfg(target_os = "linux")]
    {
        linux::monitors()
    }
    #[cfg(not(target_os = "linux"))]
    settings::enumerate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacing_slows_down_only_while_nothing_changes() {
        let mut pacer = Pacer::new(20);
        let base = std::time::Duration::from_millis(50);
        for _ in 0..19 {
            assert_eq!(pacer.next(false), base);
        }
        assert_eq!(pacer.next(false), IDLE_PERIOD);
        assert_eq!(pacer.next(true), base);
    }
}
