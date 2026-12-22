//! DXGI Desktop Duplication: Windows hands over a frame only when the desktop
//! changed, and only the chosen region is copied to the CPU.

use crate::{CaptureSettings, ScreenError, ScreenFrame, ScreenHandle, FRAME_H, FRAME_W};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_capture::d3d11::StagingTexture;
use windows_capture::dxgi_duplication_api::{DxgiDuplicationApi, DxgiDuplicationFormat, Error};
use windows_capture::monitor::Monitor;

fn failed(error: impl std::fmt::Display) -> ScreenError {
    ScreenError::Capture(error.to_string())
}

fn open(device_name: &str) -> Result<DxgiDuplicationApi, ScreenError> {
    let monitor = Monitor::enumerate()
        .map_err(failed)?
        .into_iter()
        .find(|m| m.device_name().is_ok_and(|n| n == device_name))
        .ok_or(ScreenError::NoMonitor)?;
    DxgiDuplicationApi::new_options(monitor, &[DxgiDuplicationFormat::Bgra8]).map_err(failed)
}

/// Publishes frames until `stop` is set. Returns an error when duplication
/// cannot be used (rotated monitor, second GPU, remote session, secure
/// desktop for longer than a moment); the caller then takes screenshots.
pub(super) fn duplicate(
    monitor: &xcap::Monitor,
    settings: &CaptureSettings,
    target: &ScreenHandle,
    stop: &AtomicBool,
) -> Result<(), ScreenError> {
    // Duplicated images are not rotated like the desktop.
    if monitor.rotation().map_err(failed)? != 0.0 {
        return Err(failed("rotated monitor"));
    }
    let name = monitor.name().map_err(failed)?;
    let period = Duration::from_secs_f64(1.0 / f64::from(settings.fps.clamp(1, 60)));
    let mut duplication = open(&name)?;
    let mut staging: Option<StagingTexture> = None;
    let mut lost = 0u32;
    while !stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        let mut reopen = false;
        match duplication.acquire_next_frame(100) {
            // Only the mouse pointer moved.
            Ok(frame) if frame.frame_info().LastPresentTime == 0 => {}
            Ok(mut frame) => {
                lost = 0;
                let (x, y, w, h) = settings.pixels(frame.width(), frame.height());
                if staging
                    .as_ref()
                    .is_none_or(|s| s.desc().Width != w || s.desc().Height != h)
                {
                    let format = frame.texture_desc().Format;
                    staging =
                        Some(StagingTexture::new(frame.device(), w, h, format).map_err(failed)?);
                }
                let Some(texture) = staging.as_mut() else {
                    continue;
                };
                let mut buffer = frame
                    .buffer_crop_with(texture, x, y, x + w, y + h)
                    .map_err(failed)?;
                let stride = buffer.row_pitch() as usize;
                let small = ScreenFrame::downscale(
                    buffer.as_raw_buffer(),
                    w as usize,
                    h as usize,
                    stride,
                    true,
                    FRAME_W,
                    FRAME_H,
                );
                crate::publish(target, small, settings.ignore_black_bars);
            }
            Err(Error::Timeout) => {}
            Err(Error::AccessLost) => reopen = true,
            Err(error) => return Err(failed(error)),
        }
        if reopen {
            lost += 1;
            if lost > 20 {
                return Err(failed("desktop duplication keeps being lost"));
            }
            // Resolution changes and the secure desktop end a duplication.
            drop(duplication);
            staging = None;
            std::thread::sleep(Duration::from_millis(250));
            duplication = open(&name)?;
        }
        if let Some(rest) = period.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    Ok(())
}
