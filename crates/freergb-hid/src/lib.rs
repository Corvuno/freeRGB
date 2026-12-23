//! HID discovery and transport via hidapi (native backends on Windows and
//! Linux, no C toolchain dependency for hidapi itself).

pub mod descriptor;
mod gate;
mod sibling;

use descriptor::ReportSizes;
use freergb_device_api::{HidTransport, TransportError};
use gate::{FairGate, GateGuard};
use serde::Serialize;
pub use sibling::{sibling, SiblingRule};
use std::ffi::CString;

/// Process-wide gate around every hidapi call.
///
/// 2026-10-18: with one worker thread per device, concurrent HID traffic
/// (hub I/O, hot-plug enumeration) during a K70 CORE transfer left the
/// keyboard's vendor interface refusing output reports until it was
/// re-plugged. Single-threaded access never showed this, so all calls are
/// serialised here. Each critical section is one report (~1-5 ms).
static HID_IO: FairGate = FairGate::new();

fn io_gate() -> GateGuard<'static> {
    HID_IO.lock()
}

/// One HID interface (Windows: top-level collection) as enumerated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HidInterfaceInfo {
    pub vid: u16,
    pub pid: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub path: String,
}

#[derive(Debug, thiserror::Error)]
pub enum HidError {
    #[error("hidapi: {0}")]
    Api(#[from] hidapi::HidError),
    #[error("interface not found: {0}")]
    NotFound(String),
    #[error("could not determine report sizes: {0}")]
    ReportSizes(String),
    #[error("second interface of this device: {0}")]
    Sibling(String),
}

/// Enumerates all HID interfaces. Read-only.
pub fn enumerate() -> Result<Vec<HidInterfaceInfo>, HidError> {
    let _gate = io_gate();
    let api = hidapi::HidApi::new()?;
    let mut v: Vec<_> = api
        .device_list()
        .map(|d| HidInterfaceInfo {
            vid: d.vendor_id(),
            pid: d.product_id(),
            interface: d.interface_number(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            serial: d
                .serial_number()
                .map(str::to_owned)
                .filter(|s| !s.is_empty()),
            path: d.path().to_string_lossy().into_owned(),
        })
        .collect();
    v.sort_by(|a, b| {
        (a.vid, a.pid, a.interface, a.usage_page, a.usage).cmp(&(
            b.vid,
            b.pid,
            b.interface,
            b.usage_page,
            b.usage,
        ))
    });
    Ok(v)
}

/// Finds the first interface with the given VID/PID/usage page/usage.
pub fn find(vid: u16, pid: u16, usage_page: u16, usage: u16) -> Result<HidInterfaceInfo, HidError> {
    enumerate()?
        .into_iter()
        .find(|i| i.vid == vid && i.pid == pid && i.usage_page == usage_page && i.usage == usage)
        .ok_or_else(|| {
            HidError::NotFound(format!(
                "{vid:04x}:{pid:04x} up {usage_page:#06x} u {usage:#06x}"
            ))
        })
}

/// An opened HID interface implementing [`HidTransport`].
pub struct HidapiTransport {
    dev: hidapi::HidDevice,
    sizes: ReportSizes,
    pad: bool,
}

impl HidapiTransport {
    /// Opens `info.path` and derives report lengths from the report descriptor.
    pub fn open(info: &HidInterfaceInfo) -> Result<Self, HidError> {
        let _gate = io_gate();
        let api = hidapi::HidApi::new()?;
        let path =
            CString::new(info.path.clone()).map_err(|e| HidError::NotFound(e.to_string()))?;
        let dev = api.open_path(&path)?;
        let mut buf = vec![0u8; hidapi::MAX_REPORT_DESCRIPTOR_SIZE];
        let n = dev.get_report_descriptor(&mut buf)?;
        let sizes = descriptor::parse_report_sizes(&buf[..n]).map_err(HidError::ReportSizes)?;
        tracing::debug!(path = %info.path, ?sizes, "opened HID interface");
        Ok(Self {
            dev,
            sizes,
            pad: true,
        })
    }

    /// Like [`Self::open`], but output reports keep their own length, as
    /// hidapi sends them. Needed where one interface has output reports of
    /// different lengths: on Linux padding would lengthen the short ones.
    /// (Windows always takes the longest length; hidapi pads there itself.)
    pub fn open_exact(info: &HidInterfaceInfo) -> Result<Self, HidError> {
        let mut transport = Self::open(info)?;
        transport.pad = false;
        Ok(transport)
    }

    pub fn report_sizes(&self) -> ReportSizes {
        self.sizes
    }
}

fn io(e: hidapi::HidError) -> TransportError {
    let msg = e.to_string();
    // Windows ERROR_DEVICE_NOT_CONNECTED (1167), Linux ENODEV: the device was
    // unplugged and this handle can never work again.
    let lower = msg.to_lowercase();
    if msg.contains("os error 1167")
        || lower.contains("not connected")
        || lower.contains("no such device")
    {
        TransportError::Disconnected
    } else {
        TransportError::Io(msg)
    }
}

impl HidTransport for HidapiTransport {
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        let len = self.output_report_len();
        if report.len() > len {
            return Err(TransportError::Io(format!(
                "report {} > output length {len}",
                report.len()
            )));
        }
        let mut buf = report.to_vec();
        if self.pad {
            buf.resize(len, 0);
        }
        let _gate = io_gate();
        self.dev.write(&buf).map_err(io)
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError> {
        let _gate = io_gate();
        self.dev.read_timeout(buf, timeout_ms).map_err(io)
    }

    fn send_feature(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        let _gate = io_gate();
        self.dev.send_feature_report(report).map_err(io)?;
        Ok(report.len())
    }

    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        let _gate = io_gate();
        self.dev.get_feature_report(buf).map_err(io)
    }

    fn serial_string(&mut self) -> Result<Option<String>, TransportError> {
        let _gate = io_gate();
        self.dev.get_serial_number_string().map_err(io)
    }
    fn product_string(&mut self) -> Result<Option<String>, TransportError> {
        let _gate = io_gate();
        self.dev.get_product_string().map_err(io)
    }

    fn output_report_len(&self) -> usize {
        self.sizes.output_with_id()
    }

    fn input_report_len(&self) -> usize {
        self.sizes.input_with_id()
    }
}
