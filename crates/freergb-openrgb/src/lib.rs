//! Client and server for the OpenRGB network SDK.
//!
//! Written from the published protocol description (`Documentation/OpenRGBSDK.md`)
//! and publicly documented enum values; contains no OpenRGB code. Speaks
//! protocol versions 0 to 5. OpenRGB 1.0 offers version 6 and falls back to
//! what the client asks for. See `docs/OPENRGB_CLIENT.md` and
//! `docs/OPENRGB_SERVER.md`.
//!
//! * [`wire`]: packets and data blocks, no I/O.
//! * [`link`]: one TCP session with reconnect detection and list updates.
//! * [`device`]: an OpenRGB controller as an [`freergb_device_api::RgbDevice`].
//! * [`server`]: an SDK server on the loopback interface.
//! * [`usb`]: which USB device an OpenRGB controller is.
//! * [`sim`]: a simulated server for tests; never used by the service.

pub mod device;
pub mod link;
pub mod server;
pub mod sim;
pub mod usb;
pub mod wire;

pub use device::OpenRgbDevice;
pub use link::{Link, Snapshot};
pub use wire::Controller;

/// Default port of the OpenRGB SDK server.
pub const DEFAULT_PORT: u16 = 6742;
