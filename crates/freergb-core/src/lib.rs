//! Platform-independent RGB core of freeRGB.
//!
//! This crate has no I/O and no platform dependencies. It defines the colour
//! model, LED layouts, the effect canvas and per-device frames that every other
//! crate builds on.

pub mod audio;
pub mod balance;
pub mod canvas;
pub mod color;
pub mod frame;
pub mod layout;
pub mod lhm;
pub mod screen;
pub mod temperatures;

pub use audio::AudioFeatures;
pub use balance::{Balance, Curves, Spot, Spots};
pub use canvas::{led_places, Block, Canvas, Orientation, Region, Rotation, CANVAS_ASPECT};
pub use color::{ColorCorrection, Hsv, Rgb, MAX_BOOST};
pub use frame::Frame;
pub use layout::{line_position, ring_position, start_marks, LayoutError, Led, LedLayout, Mark};
pub use screen::ScreenFrame;
pub use temperatures::Temperatures;

/// Program version, with the name of a special build (`FREERGB_BUILD` while
/// compiling) so that a mix of two builds is visible.
pub fn version() -> String {
    match option_env!("FREERGB_BUILD") {
        Some(build) => format!("{} ({build})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_owned(),
    }
}
