//! LED strips on the network (docs/NETWORK_LEDS.md): E1.31 and DDP over UDP,
//! and the LED count of a WLED controller over HTTP.
//!
//! Only unicast addresses from the local network are accepted. There is no
//! discovery, no multicast, no broadcast and no name resolution, so nothing
//! but an address the user entered is ever contacted.
pub mod ddp;
mod device;
pub mod e131;
pub mod lifx;
pub mod wled;
pub mod yeelight;

pub use device::{NetDevice, Protocol, Target, TargetError, MAX_LEDS};

use freergb_core::Rgb;

/// Channel bytes of a frame: `R G B`, or `R G B W` with the common part of the
/// three colours moved to the white LED.
pub fn channels(colors: &[Rgb], rgbw: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(colors.len() * if rgbw { 4 } else { 3 });
    for c in colors {
        if rgbw {
            let w = c.r.min(c.g).min(c.b);
            out.extend([c.r - w, c.g - w, c.b - w, w]);
        } else {
            out.extend([c.r, c.g, c.b]);
        }
    }
    out
}
