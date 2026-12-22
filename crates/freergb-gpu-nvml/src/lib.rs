//! Minimal safe wrapper over the NVIDIA Management Library fan functions.
//!
//! NVML ships with the NVIDIA driver; it is loaded at runtime from the system
//! directory and never bundled. Setting fan speed needs administrator/root
//! rights. `release` restores the driver's automatic fan policy.
#![allow(unsafe_code)]
use std::ffi::{c_char, c_int, c_uint, c_void};

/// One NVML fan. `id` is stable across restarts (`nvml:<GPU UUID>/fan<N>`).
#[derive(Clone, Debug, PartialEq)]
pub struct NvmlFan {
    pub id: String,
    pub gpu_name: String,
    pub index: u32,
    pub duty_percent: Option<f32>,
    pub controllable: bool,
    pub reason: Option<String>,
    pub min_percent: f32,
}

type Device = *mut c_void;
type Ret = c_uint;
const SUCCESS: Ret = 0;
const NO_PERMISSION: Ret = 4;
const NOT_SUPPORTED: Ret = 3;
const MAX_DEVICES: c_uint = 16;
const MAX_FANS: c_uint = 8;

struct Api {
    _lib: libloading::Library,
    shutdown: unsafe extern "C" fn() -> Ret,
    count: unsafe extern "C" fn(*mut c_uint) -> Ret,
    handle: unsafe extern "C" fn(c_uint, *mut Device) -> Ret,
    uuid: unsafe extern "C" fn(Device, *mut c_char, c_uint) -> Ret,
    name: unsafe extern "C" fn(Device, *mut c_char, c_uint) -> Ret,
    num_fans: unsafe extern "C" fn(Device, *mut c_uint) -> Ret,
    speed: unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> Ret,
    min_max: unsafe extern "C" fn(Device, *mut c_uint, *mut c_uint) -> Ret,
    set_speed: unsafe extern "C" fn(Device, c_uint, c_uint) -> Ret,
    set_default: unsafe extern "C" fn(Device, c_uint) -> Ret,
    temperature: TemperatureApi,
}

type TemperatureV = unsafe extern "C" fn(Device, *mut Temperature) -> Ret;
type TemperatureLegacy = unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> Ret;

/// Both are optional: NVIDIA deprecated the old call and older drivers lack
/// the new one. A missing temperature must not disable fan discovery.
#[derive(Clone, Copy, Default)]
struct TemperatureApi {
    current: Option<TemperatureV>,
    legacy: Option<TemperatureLegacy>,
}

/// `nvmlTemperature_v1_t`.
#[repr(C)]
struct Temperature {
    version: c_uint,
    sensor: c_uint,
    celsius: c_int,
}
/// `NVML_STRUCT_VERSION(Temperature, 1)`: struct size and version 1.
const TEMPERATURE_V1: c_uint = std::mem::size_of::<Temperature>() as c_uint | 1 << 24;
/// `NVML_TEMPERATURE_GPU`: the GPU die sensor.
const SENSOR_GPU: c_uint = 0;

impl TemperatureApi {
    /// Failed and implausible readings are `None`.
    ///
    /// # Safety
    /// The functions must follow nvml.h and accept `dev`.
    unsafe fn read(&self, dev: Device) -> Option<f32> {
        let current = self.current.and_then(|get| {
            let mut value = Temperature {
                version: TEMPERATURE_V1,
                sensor: SENSOR_GPU,
                celsius: 0,
            };
            (get(dev, &mut value) == SUCCESS).then_some(value.celsius)
        });
        let celsius = current.or_else(|| {
            let mut value = 0;
            (self.legacy?(dev, SENSOR_GPU, &mut value) == SUCCESS)
                .then(|| c_int::try_from(value).ok())
                .flatten()
        })?;
        (-20..=150).contains(&celsius).then_some(celsius as f32)
    }
}

pub struct Nvml {
    api: Api,
    /// fan id -> (device handle, fan index); handles live until shutdown.
    fans: Vec<(String, Device, c_uint)>,
}

// NVML is documented thread-safe; handles are opaque driver pointers used
// only through `&mut self`.
unsafe impl Send for Nvml {}

fn library_path() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        // Absolute System32 path: never resolve the DLL via the search path.
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::path::PathBuf::from(root)
            .join("System32")
            .join("nvml.dll")
    }
    #[cfg(not(windows))]
    {
        "libnvidia-ml.so.1".into()
    }
}

fn text(buffer: &[c_char]) -> String {
    let bytes: Vec<u8> = buffer
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn check(ret: Ret, what: &str) -> Result<(), String> {
    match ret {
        SUCCESS => Ok(()),
        NO_PERMISSION => Err(format!("{what}: NVML needs administrator/root rights")),
        NOT_SUPPORTED => Err(format!("{what}: not supported by this GPU/driver")),
        other => Err(format!("{what}: NVML error {other}")),
    }
}

impl Nvml {
    pub fn load() -> Result<Self, String> {
        // SAFETY: loading the driver's NVML and resolving documented C
        // symbols with their nvml.h signatures.
        unsafe {
            let lib = libloading::Library::new(library_path()).map_err(|e| e.to_string())?;
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes())
                        .map_err(|e| format!("{}: {e}", $name))?
                };
            }
            let init: unsafe extern "C" fn() -> Ret = sym!("nvmlInit_v2");
            let api = Api {
                shutdown: sym!("nvmlShutdown"),
                count: sym!("nvmlDeviceGetCount_v2"),
                handle: sym!("nvmlDeviceGetHandleByIndex_v2"),
                uuid: sym!("nvmlDeviceGetUUID"),
                name: sym!("nvmlDeviceGetName"),
                num_fans: sym!("nvmlDeviceGetNumFans"),
                speed: sym!("nvmlDeviceGetFanSpeed_v2"),
                min_max: sym!("nvmlDeviceGetMinMaxFanSpeed"),
                set_speed: sym!("nvmlDeviceSetFanSpeed_v2"),
                set_default: sym!("nvmlDeviceSetDefaultFanSpeed_v2"),
                temperature: TemperatureApi {
                    current: lib.get(b"nvmlDeviceGetTemperatureV\0").ok().map(|s| *s),
                    legacy: lib.get(b"nvmlDeviceGetTemperature\0").ok().map(|s| *s),
                },
                _lib: lib,
            };
            check(init(), "nvmlInit")?;
            Ok(Self {
                api,
                fans: Vec::new(),
            })
        }
    }

    fn lookup(&self, id: &str) -> Result<(Device, c_uint), String> {
        self.fans
            .iter()
            .find(|(f, _, _)| f == id)
            .map(|(_, d, i)| (*d, *i))
            .ok_or_else(|| "unknown NVIDIA fan".into())
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: matching nvmlInit_v2 from `load`.
        unsafe { (self.api.shutdown)() };
    }
}

impl Nvml {
    pub fn discover(&mut self) -> Vec<NvmlFan> {
        let mut out = Vec::new();
        self.fans.clear();
        let api = &self.api;
        // SAFETY: out-pointers and buffers sized as the NVML API requires.
        unsafe {
            let mut count = 0;
            if (api.count)(&mut count) != SUCCESS {
                return out;
            }
            for d in 0..count.min(MAX_DEVICES) {
                let mut dev: Device = std::ptr::null_mut();
                if (api.handle)(d, &mut dev) != SUCCESS {
                    continue;
                }
                let mut uuid = [0 as c_char; 96];
                let mut name = [0 as c_char; 96];
                if (api.uuid)(dev, uuid.as_mut_ptr(), 96) != SUCCESS {
                    continue;
                }
                let _ = (api.name)(dev, name.as_mut_ptr(), 96);
                let (mut min, mut max) = (0, 100);
                let _ = (api.min_max)(dev, &mut min, &mut max);
                let mut fans = 0;
                let fans_ret = (api.num_fans)(dev, &mut fans);
                for f in 0..fans.min(MAX_FANS) {
                    let mut speed = 0;
                    let read = (api.speed)(dev, f, &mut speed);
                    let id = format!("nvml:{}/fan{f}", text(&uuid));
                    self.fans.push((id.clone(), dev, f));
                    out.push(NvmlFan {
                        id,
                        gpu_name: text(&name),
                        index: f,
                        duty_percent: (read == SUCCESS).then_some(speed as f32),
                        controllable: fans_ret == SUCCESS,
                        reason: None,
                        min_percent: min.min(100) as f32,
                    });
                }
            }
        }
        out
    }

    /// GPU temperature; `gpu_id` is a fan id without `/fan<N>`. Read-only.
    pub fn temperature_c(&self, gpu_id: &str) -> Option<f32> {
        let (_, dev, _) = self.fans.iter().find(|(id, _, _)| {
            id.strip_prefix(gpu_id)
                .is_some_and(|rest| rest.starts_with("/fan"))
        })?;
        // SAFETY: valid handle from discover.
        unsafe { self.api.temperature.read(*dev) }
    }

    pub fn take_control(&mut self, id: &str) -> Result<(), String> {
        // NVML switches to manual on the first SetFanSpeed; probe the
        // current speed so permission problems surface before the journal
        // records a fan that was never touched.
        let (dev, fan) = self.lookup(id)?;
        let mut speed = 0;
        // SAFETY: valid handle from discover; out-pointer.
        check(
            unsafe { (self.api.speed)(dev, fan, &mut speed) },
            "read fan",
        )?;
        check(
            unsafe { (self.api.set_speed)(dev, fan, speed.clamp(40, 100)) },
            "take control",
        )
    }

    pub fn set_duty(&mut self, id: &str, percent: f32) -> Result<(), String> {
        let (dev, fan) = self.lookup(id)?;
        let speed = percent.round().clamp(0.0, 100.0) as c_uint;
        // SAFETY: valid handle from discover.
        check(
            unsafe { (self.api.set_speed)(dev, fan, speed) },
            "set fan speed",
        )
    }

    pub fn release(&mut self, id: &str) -> Result<(), String> {
        let (dev, fan) = self.lookup(id)?;
        // SAFETY: valid handle from discover.
        check(
            unsafe { (self.api.set_default)(dev, fan) },
            "restore driver auto",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn current(dev: Device, out: *mut Temperature) -> Ret {
        let out = &mut *out;
        assert_eq!((out.version, out.sensor), (0x0100_000C, 0));
        out.celsius = *(dev as *const c_int);
        SUCCESS
    }
    unsafe extern "C" fn current_fails(_: Device, _: *mut Temperature) -> Ret {
        NOT_SUPPORTED
    }
    unsafe extern "C" fn legacy(_: Device, sensor: c_uint, out: *mut c_uint) -> Ret {
        assert_eq!(sensor, 0);
        *out = 48;
        SUCCESS
    }
    unsafe extern "C" fn legacy_fails(_: Device, _: c_uint, out: *mut c_uint) -> Ret {
        *out = 48;
        NOT_SUPPORTED
    }

    fn read(
        current: Option<TemperatureV>,
        legacy: Option<TemperatureLegacy>,
        mut celsius: c_int,
    ) -> Option<f32> {
        // The fake functions only read the integer behind the handle.
        unsafe { TemperatureApi { current, legacy }.read(&mut celsius as *mut _ as Device) }
    }

    #[test]
    fn prefers_the_current_call_and_falls_back_to_the_old_one() {
        assert_eq!(read(Some(current), Some(legacy), 63), Some(63.0));
        assert_eq!(read(Some(current_fails), Some(legacy), 63), Some(48.0));
        assert_eq!(read(None, Some(legacy), 63), Some(48.0));
    }

    #[test]
    fn failed_missing_and_implausible_readings_have_no_value() {
        assert_eq!(read(Some(current_fails), Some(legacy_fails), 63), None);
        assert_eq!(read(None, None, 63), None);
        assert_eq!(read(Some(current), None, 151), None);
        assert_eq!(read(Some(current), None, -21), None);
    }
}
