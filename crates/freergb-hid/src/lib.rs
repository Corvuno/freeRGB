//! HID discovery and transport via hidapi (native backends on Windows and
//! Linux, no C toolchain dependency for hidapi itself).

pub mod descriptor;
mod gate;
mod presence;
mod sibling;

use descriptor::ReportSizes;
use freergb_device_api::{HidTransport, TransportError};
use gate::{FairGate, GateGuard};
use serde::Serialize;
pub use sibling::{sibling, SiblingRule};
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The last look after a change, for names that arrive late.
const LAST_LOOK: Duration = Duration::from_secs(60);
/// A listing that takes longer is written to the log.
const SLOW_LISTING: Duration = Duration::from_millis(100);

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

/// Runs `f` with the one hidapi context of this process.
///
/// Creating a context lists every HID device, which opens each of them and holds
/// up all lighting meanwhile. Opening a device by its path needs no list, so a
/// device that is retried every few seconds must not cause one.
fn with_api<T>(
    f: impl FnOnce(&mut hidapi::HidApi) -> hidapi::HidResult<T>,
) -> hidapi::HidResult<T> {
    static API: Mutex<Option<hidapi::HidApi>> = Mutex::new(None);
    let mut api = API.lock().unwrap_or_else(|e| e.into_inner());
    let api = match &mut *api {
        Some(api) => api,
        none => none.insert(hidapi::HidApi::new()?),
    };
    f(api)
}

/// Opens one device by its path. The caller holds the gate.
fn open_path(path: &str) -> Result<hidapi::HidDevice, HidError> {
    let path = CString::new(path).map_err(|e| HidError::NotFound(e.to_string()))?;
    Ok(with_api(|api| api.open_path(&path))?)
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

/// Whether the last line about a slow listing is long enough ago.
fn worth_a_line() -> bool {
    const QUIET: Duration = Duration::from_secs(600);
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let worth = last.is_none_or(|at| at.elapsed() >= QUIET);
    if worth {
        *last = Some(Instant::now());
    }
    worth
}

/// Enumerates all HID interfaces. Read-only.
pub fn enumerate() -> Result<Vec<HidInterfaceInfo>, HidError> {
    let _gate = io_gate();
    let mut v = with_api(|api| {
        let began = Instant::now();
        api.refresh_devices()?;
        let took = began.elapsed();
        if took >= SLOW_LISTING && worth_a_line() {
            tracing::info!(took_ms = took.as_millis() as u64, "slow device listing");
        }
        Ok(api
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
            .collect::<Vec<_>>())
    })?;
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

/// The list from last time, and what was attached then.
struct Known {
    attached: Vec<String>,
    list: Vec<HidInterfaceInfo>,
    /// Listings since the last change. Right after plugging in, some of the
    /// names may still be missing.
    looks: u32,
    at: Instant,
}

impl Known {
    fn due(&self) -> bool {
        match self.looks {
            0 | 1 => true,
            2 => self.at.elapsed() >= LAST_LOOK,
            _ => false,
        }
    }
}

static FORGET: AtomicBool = AtomicBool::new(false);

/// The next [`enumerate_changed`] asks the devices again.
pub fn forget() {
    FORGET.store(true, Ordering::SeqCst);
}

/// Like [`enumerate`], but only asks the devices again when something was
/// plugged in or out, or after [`forget`]. A full listing opens every device
/// and holds up all other HID traffic meanwhile.
pub fn enumerate_changed() -> Result<Vec<HidInterfaceInfo>, HidError> {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let attached = presence::attached();
    let forget = FORGET.swap(false, Ordering::SeqCst);
    let same = known
        .as_ref()
        .is_some_and(|k| !attached.is_empty() && k.attached == attached);
    if let Some(k) = known.as_ref() {
        if same && !forget && !k.due() {
            return Ok(k.list.clone());
        }
    }
    let looks = match known.as_ref() {
        Some(k) if same => k.looks.saturating_add(1),
        _ => 1,
    };
    let list = enumerate()?;
    *known = Some(Known {
        attached,
        list: list.clone(),
        looks,
        at: Instant::now(),
    });
    Ok(list)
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
        let dev = open_path(&info.path)?;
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

/// Repeats a read that does not wait until something arrives. A negative
/// timeout waits forever, like hidapi's.
fn poll_read(
    timeout_ms: i32,
    mut read: impl FnMut() -> Result<usize, TransportError>,
) -> Result<usize, TransportError> {
    let started = Instant::now();
    let limit = u64::try_from(timeout_ms).ok().map(Duration::from_millis);
    loop {
        let n = read()?;
        if n > 0 || limit.is_some_and(|limit| started.elapsed() >= limit) {
            return Ok(n);
        }
        std::thread::sleep(Duration::from_millis(1));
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
        // Waiting with the gate held would hold up every other device. The
        // read stays pending in between, so nothing that arrives is lost.
        poll_read(timeout_ms, || {
            let _gate = io_gate();
            self.dev.read_timeout(buf, 0).map_err(io)
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_a_report_leaves_room_for_other_devices() {
        let mut tries = 0;
        let late = poll_read(1000, || {
            tries += 1;
            Ok(if tries < 4 { 0 } else { 7 })
        });
        assert_eq!((late.unwrap(), tries), (7, 4));

        let started = Instant::now();
        assert_eq!(poll_read(20, || Ok(0)).unwrap(), 0);
        assert!(started.elapsed() >= Duration::from_millis(20));

        let mut tries = 0;
        let now = poll_read(0, || {
            tries += 1;
            Ok(0)
        });
        assert_eq!((now.unwrap(), tries), (0, 1), "no wait, one look");
        assert!(poll_read(-1, || Err(TransportError::Disconnected)).is_err());
    }

    #[test]
    fn the_list_stays_the_same_while_nothing_is_plugged_in() {
        let (Ok(a), Ok(b), Ok(c)) = (enumerate(), enumerate_changed(), enumerate_changed()) else {
            return; // No HID support on this machine.
        };
        // Without this every look would be a full listing.
        assert_eq!(a.is_empty(), presence::attached().is_empty());
        assert_eq!((&a, &b), (&b, &c));
    }

    #[test]
    fn a_steady_list_is_asked_for_three_times() {
        let known = |looks, age| Known {
            attached: Vec::new(),
            list: Vec::new(),
            looks,
            at: Instant::now().checked_sub(age).unwrap(),
        };
        let soon = Duration::from_millis(1);
        assert!(known(1, soon).due());
        assert!(!known(2, soon).due());
        assert!(known(2, LAST_LOOK).due());
        assert!(!known(3, LAST_LOOK * 2).due());
    }
}
