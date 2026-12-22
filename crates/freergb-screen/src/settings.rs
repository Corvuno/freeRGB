//! What to capture, and which monitors exist.

use crate::ScreenError;
use freergb_core::Region;
use serde::{Deserialize, Serialize};

/// The user's screen capture choice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureSettings {
    /// [`MonitorInfo::id`]; `None` or an unplugged monitor means the primary one.
    pub monitor: Option<String>,
    /// Part of the monitor, in fractions of its width and height.
    pub region: Region,
    /// Ignore letterbox and pillarbox bars.
    pub ignore_black_bars: bool,
    /// Highest capture rate.
    pub fps: u32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            monitor: None,
            region: Region::FULL,
            ignore_black_bars: true,
            fps: 30,
        }
    }
}

impl CaptureSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=60).contains(&self.fps) {
            return Err("fps must be between 1 and 60".into());
        }
        let r = self.region;
        if !r.is_valid() || r.x + r.w > 1.001 || r.y + r.h > 1.001 {
            return Err("region must lie inside the monitor (x, y, w, h in 0..=1)".into());
        }
        if self
            .monitor
            .as_ref()
            .is_some_and(|m| m.is_empty() || m.len() > 256)
        {
            return Err("monitor must be an id from screen.monitors".into());
        }
        Ok(())
    }

    /// The region as `(x, y, width, height)` pixels of a `width` x `height`
    /// image, never empty and never outside it.
    pub(crate) fn pixels(&self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let axis = |start: f32, len: f32, size: u32| {
            let first = ((start * size as f32).round() as u32).min(size.saturating_sub(1));
            let count = ((len * size as f32).round() as u32).clamp(1, (size - first).max(1));
            (first, count)
        };
        let (x, w) = axis(self.region.x, self.region.w, width);
        let (y, h) = axis(self.region.y, self.region.h, height);
        (x, y, w, h)
    }
}

/// A monitor that can be captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn enumerate() -> Result<Vec<MonitorInfo>, ScreenError> {
    let monitors = xcap::Monitor::all().map_err(|e| ScreenError::Capture(e.to_string()))?;
    Ok(monitors
        .iter()
        .filter_map(|m| {
            let id = m.name().ok()?;
            Some(MonitorInfo {
                label: m.friendly_name().unwrap_or_else(|_| id.clone()),
                primary: m.is_primary().unwrap_or(false),
                x: m.x().unwrap_or(0),
                y: m.y().unwrap_or(0),
                width: m.width().unwrap_or(0),
                height: m.height().unwrap_or(0),
                id,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_are_validated_and_stay_inside_the_image() {
        let mut settings = CaptureSettings::default();
        assert!(settings.validate().is_ok());
        assert_eq!(settings.pixels(1920, 1080), (0, 0, 1920, 1080));
        settings.region = Region {
            x: 0.5,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        };
        assert_eq!(settings.pixels(1920, 1080), (960, 270, 960, 540));
        assert_eq!(settings.pixels(1, 1), (0, 0, 1, 1));
        settings.region.w = 0.6;
        assert!(settings.validate().is_err());
        settings.region = Region::FULL;
        settings.fps = 0;
        assert!(settings.validate().is_err());
    }
}
