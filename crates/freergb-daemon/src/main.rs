//! `freergbd` – freeRGB background service.
//!
//! Runs the render loop on a dedicated thread (HID I/O is blocking), serves
//! the local API, rescans for hot-plugged devices and hands all devices back
//! to hardware mode on exit (Ctrl+C or `daemon.shutdown`).

use anyhow::Result;
use clap::Parser;
use freergb_core::LedLayout;
use freergb_daemon::{
    engine::Engine, fan_guard, hardware, ipc, lock, startup_guard, state, SharedEngine,
};
use freergb_device_api::VirtualDevice;
use startup_guard::StartupGuard;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

fn parse_argb_counts(value: &str) -> Result<[u16; 4], String> {
    let counts = value
        .split(',')
        .map(|item| {
            item.parse::<u16>()
                .map_err(|_| "ARGB counts must be integers".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let counts: [u16; 4] = counts
        .try_into()
        .map_err(|_| "exactly four comma-separated ARGB counts are required".to_string())?;
    if counts.iter().any(|count| *count > 512) {
        return Err("ARGB counts must be 0..512".into());
    }
    Ok(counts)
}

#[derive(Parser)]
#[command(name = "freergbd", version, about = "freeRGB background service")]
struct Args {
    /// Explicit local effect release fixture for development; never configured by GUI.
    #[arg(long, hide = true)]
    effect_dev_directory: Option<std::path::PathBuf>,
    /// Isolated local endpoint suffix for integration tests, not normal clients.
    #[cfg(windows)]
    #[arg(long,hide=true,value_parser=ipc::validate_instance,requires_all=["no_hardware","no_state"])]
    ipc_instance: Option<String>,
    /// Allow user-triggered macros to send text/keys to the foreground app,
    /// whatever the switch in the app says.
    #[arg(long)]
    enable_input_macros: bool,
    /// Test override: open ASUS Aura motherboard RGB even when vendor software
    /// runs or management is switched off, with the LED counts below instead of
    /// the saved device settings. Normally motherboard RGB is configured in the GUI.
    #[arg(long)]
    enable_asus_aura: bool,
    /// Override LED counts for four ARGB headers; zero disables that header.
    #[arg(long, default_value="0,0,0,0", value_parser=parse_argb_counts, requires="enable_asus_aura")]
    asus_argb_leds: [u16; 4],
    #[arg(
        long,
        value_name = "DIR",
        help = format!(
            "Opt in to read-only motherboard sensors using a trusted LHM {} directory. Requires separately installed/running PawnIO; never installs a driver.",
            freergb_core::lhm::VERSION
        )
    )]
    mainboard_library: Option<std::path::PathBuf>,
    /// Boot-time cooling service: run headless (no GUI/login needed), apply the
    /// boot profile or remembered assignments and supervise the daemon with an
    /// independent watchdog (exit code 3 after returning all channels).
    #[arg(long)]
    cooling_service: bool,
    /// Target frames per second.
    #[arg(long, default_value_t = 30)]
    fps: u32,
    /// Do not open real hardware (API + virtual device only).
    #[arg(long)]
    no_hardware: bool,
    /// Add a virtual 16-LED strip for testing.
    #[arg(long)]
    virtual_device: bool,
    /// Add this many virtual 100-LED strips, for performance measurements.
    #[arg(long, hide = true, default_value_t = 0, value_parser = clap::value_parser!(u16).range(..=256))]
    virtual_devices: u16,
    /// Seconds between hot-plug rescans.
    #[arg(long, default_value_t = 5)]
    rescan_secs: u64,
    /// Neither restore nor save effect/brightness.
    #[arg(long)]
    no_state: bool,
    /// Do not read or control Linux hwmon motherboard fan headers.
    #[arg(long)]
    no_hwmon: bool,
    /// Also drive the Corsair iCUE LINK hub (fans/AIO lighting). Keeps the hub in
    /// software mode while running; an RPM watchdog returns it to hardware mode
    /// on any fan or pump slowdown.
    #[arg(long)]
    enable_link_hub: bool,
    /// Also load device descriptions (*.toml) from this directory. They are
    /// always treated as experimental. See docs/PLUGIN_SYSTEM.md.
    #[arg(long, value_name = "DIR")]
    user_devices: Option<std::path::PathBuf>,
    /// Explicitly trust and load a native process plugin manifest (repeatable).
    /// Hardware plugins exclude built-in hardware adapters; --no-hardware blocks them.
    #[arg(long = "plugin", value_name = "JSON")]
    plugins: Vec<std::path::PathBuf>,
    /// Disable downloadable hardware modules and device setup.
    #[arg(long)]
    no_modules: bool,
    /// Where the signed module catalog and packages come from:
    /// github:OWNER/REPO@TAG, an https:// base URL or a local directory.
    #[arg(long, env = "FREERGB_MODULE_SOURCE", default_value = freergb_modules::source::DEFAULT_SOURCE)]
    module_source: String,
    /// Additionally trust this development public key (hex) for the catalog.
    /// For local module development only; logged on every start.
    #[arg(long, value_name = "HEX")]
    module_dev_key: Option<String>,
}

fn data_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let base =
        std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("freeRGB"));
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
        .map(|d| d.join("freergb"));
    base
}

const STARTUP_MEMORY_AFTER: Duration = Duration::from_secs(30);

fn module_manager(args: &Args) -> Result<Option<Arc<freergb_modules::setup::Manager>>> {
    use freergb_modules::{setup::Manager, source::Source, store::Store, trust::TrustedKeys};
    if args.no_modules {
        return Ok(None);
    }
    let (data, config) = match (args.no_state, data_dir(), state::default_path()) {
        (false, Some(data), Some(state)) => {
            (data.join("modules"), state.parent().unwrap().to_path_buf())
        }
        _ => {
            let temporary =
                std::env::temp_dir().join(format!("freergb-modules-{}", std::process::id()));
            (temporary.join("modules"), temporary)
        }
    };
    let mut keys = TrustedKeys::builtin();
    if let Some(hex) = &args.module_dev_key {
        tracing::warn!("trusting a development module signing key");
        keys = keys.with_development_key(freergb_modules::trust::parse_key(hex)?);
    }
    if keys.is_empty() {
        tracing::warn!(
            "no module signing key in this build: only already installed modules can run"
        );
    }
    let source = Source::parse(&args.module_source)?;
    tracing::info!(source = %source.describe(), store = %data.display(), "hardware modules");
    Ok(Some(Arc::new(Manager::new(
        Store::open(data)?,
        keys,
        source,
        config,
    ))))
}

fn main() -> Result<()> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--effect-worker")
    {
        return freergb_effect_host::process::serve().map_err(Into::into);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == fan_guard::GUARD_ARG)
    {
        return fan_guard::serve(std::env::args_os().skip(2)).map_err(Into::into);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_ansi(false)
        .with_writer(|| freergb_daemon::logbuf::Tee)
        .init();
    tracing::info!(version = %freergb_core::version(), "freeRGB service");
    let mut args = Args::parse();

    // An endpoint of its own is only for tests without hardware.
    #[cfg(windows)]
    let claim = match &args.ipc_instance {
        Some(_) => None,
        None => Some(ipc::claim()),
    };
    #[cfg(not(windows))]
    let claim = Some(ipc::claim());
    let claim = match claim.transpose() {
        Ok(claim) => claim,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            tracing::error!("freeRGB is already running");
            std::process::exit(ipc::ALREADY_RUNNING);
        }
        Err(error) => return Err(error.into()),
    };

    let mut startup = StartupGuard::default();
    if !args.no_hardware && !args.no_state && !simulated_fans_only() {
        if let (Some(state), Some(boot)) = (state::default_path(), freergb_desktop::boot_identity())
        {
            startup = StartupGuard::begin(state.parent().unwrap_or(&state), &boot);
        }
    }
    if startup.held() {
        tracing::error!(
            "the computer went down right after the last starts; starting without hardware access"
        );
        args.no_hardware = true;
        args.mainboard_library = None;
        args.plugins.clear();
    }

    let mut engine = Engine::new(state::State::default().effect, args.fps);
    let effect_root = if args.no_state {
        std::env::temp_dir().join(format!("freergb-effects-{}", std::process::id()))
    } else {
        data_dir()
            .ok_or_else(|| anyhow::anyhow!("No user data directory for effects"))?
            .join("effect-marketplace")
    };
    let marketplace = match &args.effect_dev_directory {
        Some(directory) => {
            tracing::warn!(path = %directory.display(), "using local development effect release");
            freergb_effect_host::marketplace::Manager::development(effect_root, directory.clone())
        }
        None => freergb_effect_host::marketplace::Manager::new(effect_root),
    };
    engine.marketplace = match marketplace {
        Ok(manager) => Some(manager),
        Err(error) => {
            tracing::error!(%error, "marketplace unavailable; continuing with built-in effects");
            None
        }
    };
    engine.startup = startup;
    engine.keyboard.capture_allowed = !args.no_hardware;
    engine.hardware_allowed = !args.no_hardware;
    if let Some(library) = &args.mainboard_library {
        engine
            .enable_mainboard(library.clone())
            .map_err(anyhow::Error::msg)?;
    }
    if !args.no_state {
        if let Some(path) = state::default_path() {
            tracing::info!(path = %path.display(), "state file");
            engine = engine.with_state_file(path);
        }
    }
    // Independent process that returns fans if this one crashes or hangs. Fan
    // control needs the durable journal, so without state there is nothing to do.
    let guard = (!args.no_hardware && !args.no_state)
        .then(state::default_path)
        .flatten()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .map(|dir| {
            let mut sources = vec![fan_guard::Source::Gpu];
            if cfg!(target_os = "linux") && !args.no_hwmon {
                sources.push(fan_guard::Source::Hwmon);
            }
            let guard = fan_guard::GuardLink::start(dir, &sources);
            if !guard.wait_ready(Duration::from_secs(5)) {
                tracing::error!("fan guard not ready; fans stay under firmware control");
            }
            guard
        });
    if !args.no_hardware {
        // GPU fans: discovery is read-only; a fan is written only after
        // cooling.gpu.set, or for a saved assignment with acknowledgement of the
        // current safety notice. Journaled fans from a crash return first.
        let state_dir = (!args.no_state)
            .then(state::default_path)
            .flatten()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        engine.gpu = freergb_daemon::gpu_cooling::GpuCooling::new(
            freergb_daemon::gpu_cooling::GpuCooling::platform_backends(),
            state_dir,
        );
        if let Some(guard) = &guard {
            engine.gpu.set_guard(guard.clone());
        }
        engine.gpu.start();
        engine.gpu.resume(engine.onboarding.safety_acknowledged());
    }
    #[cfg(windows)]
    if !args.no_hardware {
        // Read-only drive temperatures, never inside the protected fan reader.
        engine.storage_temps.start_default();
    }
    #[cfg(target_os = "linux")]
    if !args.no_hardware && !args.no_hwmon {
        // Kernel hwmon: reading is passive; headers are written only after an
        // explicit assignment (cooling.hwmon.set), or a saved one for this board
        // with acknowledgement of the current safety notice.
        let root = std::env::var_os("FREERGB_HWMON_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "/sys/class/hwmon".into());
        let state_dir = (!args.no_state)
            .then(state::default_path)
            .flatten()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        engine.hwmon =
            freergb_daemon::hwmon::HwmonProvider::new(root, "/sys/class/dmi/id".into(), state_dir);
        if let Some(guard) = &guard {
            engine.hwmon.set_guard(guard.clone());
        }
        engine
            .hwmon
            .set_unrestricted(engine.fan_support.config.unrestricted_enabled);
        if let Err(error) = engine
            .hwmon
            .start(true, engine.onboarding.safety_acknowledged())
        {
            tracing::warn!(%error, "Linux hwmon fan provider unavailable");
        }
    }
    let manifests = args
        .plugins
        .iter()
        .map(|path| freergb_plugins::Manifest::load(path))
        .collect::<std::io::Result<Vec<_>>>()?;
    engine.controls.input_forced = args.enable_input_macros;
    if !args.no_hardware {
        // Connects only if switched on (openrgb.set); off by default.
        engine.openrgb.allow();
        engine.network.allow();
        engine.ram.allow();
    }
    engine
        .configure_plugins(manifests, !args.no_hardware)
        .map_err(anyhow::Error::msg)?;
    if engine.has_hardware_plugins() {
        tracing::warn!("hardware process plugins configured: built-in hardware adapters disabled");
    }
    engine.modules = module_manager(&args)?;
    if let Some(manager) = engine.modules.clone() {
        // One catalog file, no device data is sent. Failure keeps the cache.
        std::thread::Builder::new()
            .name("module-catalog".into())
            .spawn(move || manager.refresh_catalog())?;
    }
    engine.cooling_service.headless = args.cooling_service;
    let health = engine.cooling_service.health.clone();
    if let Some(manager) = &engine.modules {
        // Cooling plugins (API 3) live in the module store; enabling is explicit.
        let state_dir = (!args.no_state)
            .then(state::default_path)
            .flatten()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        let root = manager.store().root().to_path_buf();
        engine.cooling_plugins.start(root, state_dir);
    }
    let engine: SharedEngine = Arc::new(Mutex::new(engine));
    if args.cooling_service {
        let watched = engine.clone();
        freergb_daemon::cooling_service::spawn_watchdog(health, Default::default(), move |_| {
            // A hung engine may hold its lock: then process exit closes every
            // native transport and the worker leases return the channels.
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if let Ok(engine) = watched.try_lock() {
                    let _ = engine.cooling_sessions.stop_all();
                    drop(engine);
                    std::thread::sleep(Duration::from_millis(1500));
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
        .map_err(anyhow::Error::msg)?;
    }
    if !args.cooling_service {
        // Listens only if switched on (openrgb.server.set); off by default.
        freergb_daemon::openrgb_server::allow(&engine);
    }
    if args.virtual_device {
        lock(&engine).add_device(Box::new(VirtualDevice::new(
            "Virtual Strip",
            LedLayout::strip(16),
        )));
    }
    for number in 1..=args.virtual_devices {
        let name = format!("Bench Strip {number}");
        let device = VirtualDevice::new(&name, LedLayout::strip(100)).without_history();
        lock(&engine).add_device(Box::new(device));
    }
    let user_devices = match &args.user_devices {
        Some(dir) => {
            let (ok, errors) = freergb_protocols::descriptions::load_user_dir(dir);
            for e in &errors {
                tracing::warn!(error = %e, "skipping device description");
            }
            for d in &ok {
                tracing::warn!(name = %d.name, source = %d.source, "using user device description (experimental)");
            }
            ok
        }
        None => Vec::new(),
    };
    let scan_opts = hardware::ScanOptions {
        enable_asus_aura: args.enable_asus_aura,
        asus_argb_leds: args.asus_argb_leds,
        enable_link_hub: args.enable_link_hub,
        user_devices: Arc::new(user_devices),
    };
    let scan_devices = !args.no_hardware && !simulated_fans_only();
    if scan_devices {
        let n = hardware::scan(&engine, &scan_opts);
        tracing::info!(added = n, "initial hardware scan");
    }

    freergb_daemon::automation::spawn(engine.clone())?;

    let stop = Arc::new(AtomicBool::new(false));
    let render = {
        let engine = engine.clone();
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || render_loop(engine, stop))?
    };
    let scan = if scan_devices {
        let engine = engine.clone();
        let stop = stop.clone();
        let every = Duration::from_secs(args.rescan_secs.max(1));
        let scan = std::thread::Builder::new()
            .name("scan".into())
            .spawn(move || scan_loop(engine, stop, every, scan_opts))?;
        Some(scan)
    } else {
        None
    };

    if cfg!(windows) {
        // Drivers and the module catalog are loaded by then.
        std::thread::Builder::new()
            .name("startup-memory".into())
            .spawn(|| {
                std::thread::sleep(STARTUP_MEMORY_AFTER);
                freergb_desktop::release_startup_memory();
            })?;
    }

    // The local API needs few threads; the default is one per processor thread.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()?;
    let shutdown = Arc::new(Notify::new());
    let api_result = rt.block_on(async {
        tokio::select! {
            r = async {
                #[cfg(windows)]
                if let Some(instance) = &args.ipc_instance { return ipc::serve_instance(engine.clone(),shutdown.clone(),instance).await; }
                ipc::serve(engine.clone(),shutdown.clone(),claim.as_ref().expect("claimed without an instance")).await
            } => {
                r
            }
            _ = shutdown.notified() => { tracing::info!("shutdown requested via API"); Ok(()) },
            _ = tokio::signal::ctrl_c() => { tracing::info!("Ctrl+C"); Ok(()) },
            _ = terminated() => { tracing::info!("SIGTERM"); Ok(()) },
        }
    });

    stop.store(true, Ordering::SeqCst);
    let _ = render.join();
    if let Some(scan) = scan {
        let _ = scan.join();
    }
    lock(&engine).startup.finish();
    lock(&engine).shutdown();
    freergb_desktop::rest(true);
    if let Some(guard) = guard {
        guard.shutdown();
    }
    tracing::info!("devices released, bye");
    api_result?;
    Ok(())
}

/// Guard process tests need the real fan paths, but must never open the RGB
/// devices of the machine they run on.
fn simulated_fans_only() -> bool {
    cfg!(feature = "cooling-fixture") && std::env::var_os("FREERGB_SIM_GPU_DIR").is_some()
}

/// Resolves on SIGTERM or when Windows ends the session; both get the same
/// orderly shutdown as Ctrl+C.
async fn terminated() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        // At the end of a session systemd sends SIGHUP right after SIGTERM. The
        // handler stays, so it cannot kill the process while it releases devices.
        if let (Ok(mut terminate), Ok(mut hangup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = hangup.recv() => {}
            }
            return;
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows;
        if let (Ok(mut close), Ok(mut logoff), Ok(mut shutdown)) = (
            windows::ctrl_close(),
            windows::ctrl_logoff(),
            windows::ctrl_shutdown(),
        ) {
            tokio::select! {
                _ = close.recv() => {}
                _ = logoff.recv() => {}
                _ = shutdown.recv() => {}
            }
            return;
        }
    }
    std::future::pending::<()>().await;
}

/// A frame that takes this long is visible as a stutter.
const STUTTER: Duration = Duration::from_millis(150);
/// Starting effects and devices may take longer than a frame.
const SETTLED: Duration = Duration::from_secs(15);

/// Looks for hot-plugged devices and other lighting programs. That takes long
/// enough to be seen as a stutter, so it stays off the render thread.
fn scan_loop(
    engine: SharedEngine,
    stop: Arc<AtomicBool>,
    every: Duration,
    scan_opts: hardware::ScanOptions,
) {
    let mut last_scan = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let requested = {
            let engine = lock(&engine);
            let modules = engine
                .modules
                .as_ref()
                .is_some_and(|m| m.rescan.swap(false, Ordering::SeqCst));
            engine.openrgb.take_rescan() || modules
        };
        if requested || last_scan.elapsed() >= every {
            if requested {
                freergb_hid::forget();
            }
            let n = hardware::scan(&engine, &scan_opts);
            if n > 0 {
                tracing::info!(added = n, "hot-plug scan");
            }
            last_scan = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn render_loop(engine: SharedEngine, stop: Arc<AtomicBool>) {
    let period = Duration::from_secs_f64(1.0 / f64::from(lock(&engine).target_fps()));
    let mut last_resume = Instant::now();
    let started = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let t0 = Instant::now();
        lock(&engine).tick(t0);
        if last_resume.elapsed() >= Duration::from_secs(1) {
            last_resume = Instant::now();
            lock(&engine).resume_cooling();
            if started.elapsed() >= startup_guard::PROVEN {
                lock(&engine).startup.finish();
            }
        }
        if t0.elapsed() >= STUTTER && started.elapsed() >= SETTLED {
            tracing::warn!(took_ms = t0.elapsed().as_millis(), "the lights stood still");
        }
        // A guest may use the whole frame interval, especially in debug builds.
        // Always release CPU time between frames so pending API workers can
        // acquire the engine mutex even when rendering misses its target FPS.
        std::thread::sleep(
            period
                .saturating_sub(t0.elapsed())
                .max(Duration::from_millis(1)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aura_header_counts_are_explicit_and_bounded_without_opening_hardware() {
        let defaults = Args::try_parse_from(["freergbd", "--no-hardware"]).unwrap();
        assert!(!defaults.enable_asus_aura);
        assert_eq!(defaults.asus_argb_leds, [0; 4]);
        assert!(Args::try_parse_from(["freergbd", "--asus-argb-leds", "1,2,3,4"]).is_err());
        for counts in ["513,0,0,0", "-1,0,0,0", "1,2,3", "1,2,3,4,5"] {
            assert!(
                Args::try_parse_from([
                    "freergbd",
                    "--enable-asus-aura",
                    "--asus-argb-leds",
                    counts
                ])
                .is_err(),
                "{counts}"
            );
        }
        assert_eq!(
            Args::try_parse_from([
                "freergbd",
                "--enable-asus-aura",
                "--asus-argb-leds",
                "512,12,0,0"
            ])
            .unwrap()
            .asus_argb_leds,
            [512, 12, 0, 0]
        );
    }
    #[cfg(windows)]
    #[test]
    fn isolated_endpoint_requires_no_hardware_and_no_user_state() {
        assert!(Args::try_parse_from(["freergbd", "--ipc-instance", "test"]).is_err());
        assert!(
            Args::try_parse_from(["freergbd", "--no-hardware", "--ipc-instance", "test"]).is_err()
        );
        assert!(Args::try_parse_from([
            "freergbd",
            "--no-hardware",
            "--no-state",
            "--ipc-instance",
            "test-1"
        ])
        .is_ok());
        for instance in ["", r"..\elsewhere", r"\\remote\pipe", "a b"] {
            assert!(Args::try_parse_from([
                "freergbd",
                "--no-hardware",
                "--no-state",
                "--ipc-instance",
                instance
            ])
            .is_err());
        }
    }
}
