//! `freergb` command line tool.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use freergb_core::{Canvas, Region, Rgb};
use freergb_device_api::{RgbDevice, VirtualDevice};
use freergb_effects::EffectSpec;
use freergb_hid::HidapiTransport;
use freergb_protocols::corsair_bragi::{BragiDevice, BragiModel};
use freergb_protocols::registry;
use std::time::{Duration, Instant};

mod cooling;

#[derive(Parser)]
#[command(
    name = "freergb",
    version,
    about = "freeRGB RGB control: discovery and diagnostics"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Installer helper: gracefully stop only the daemon from this directory.
    StopInstalledDaemon {
        #[arg(long)]
        directory: std::path::PathBuf,
    },
    /// List HID interfaces and matching adapters (read-only).
    Discover {
        #[arg(long)]
        json: bool,
        /// Show all interfaces, not only RGB vendors / matched ones.
        #[arg(long)]
        all: bool,
    },
    /// Render an effect into a virtual device and print frame checksums.
    DemoVirtual {
        #[arg(long, value_enum, default_value_t = EffectArg::Rainbow)]
        effect: EffectArg,
        #[arg(long, default_value_t = 5)]
        frames: u32,
    },
    /// Corsair Bragi devices (K70 CORE).
    Bragi {
        #[command(subcommand)]
        cmd: BragiCmd,
        /// RESEARCH ONLY: send stream packets back to back and collect acks afterwards.
        /// Hangs the K70 CORE vendor interface after ~0.1-2.5 min (re-plug needed).
        #[arg(long, global = true)]
        pipelined: bool,
        /// USB product id (hex).
        #[arg(long, default_value = "1bfd", global = true)]
        pid: String,
    },
    /// Read-only probe of the Corsair iCUE LINK hub: firmware, mode, child
    /// devices, fan RPM, temperatures. Never changes mode or fan settings.
    LinkProbe {
        /// Also print every raw request/response (hex).
        #[arg(long)]
        raw: bool,
        /// Switch to software mode only for the sensor/child reads, then back to
        /// hardware mode (verified). Fans and pump are attached to the hub.
        #[arg(long)]
        software_window: bool,
    },
    /// Put the iCUE LINK hub back into hardware mode (verified by read-back).
    LinkRestore,
    /// Reversible lighting test on the iCUE LINK hub: fan 1 red, fan 2 green,
    /// fan 3 blue, AIO white, LCD ring magenta, LX fan yellow. Watches fan/pump RPM, aborts on
    /// a drop, always returns the hub to hardware mode (verified).
    LinkLightTest {
        #[arg(long, default_value_t = 10.0)]
        seconds: f32,
    },
    /// Captures the primary monitor for a few seconds and prints the average
    /// colour of a coarse grid (nothing is saved).
    ScreenProbe {
        #[arg(long, default_value_t = 3.0)]
        seconds: f32,
    },
    /// Shows level and frequency bands of the system audio (no RGB hardware).
    AudioMeter {
        #[arg(long, default_value_t = 5.0)]
        seconds: f32,
    },
    /// Check a device description (TOML) without touching any hardware.
    ValidateDevice { file: std::path::PathBuf },
    /// Fan control through the running freergbd (list/status/set/profiles/stop).
    Cooling(cooling::CoolingArgs),
    /// Call a method on the running freergbd, e.g. `ctl color.set '{"color":"#ff0000"}'`.
    Ctl {
        method: String,
        /// JSON params object.
        params: Option<String>,
    },
    /// Print changes reported by freergbd until interrupted, one JSON per line.
    Watch {
        /// lighting, devices, sensors, cooling, frames.
        #[arg(default_values_t = ["lighting".to_owned(), "devices".to_owned()])]
        topics: Vec<String>,
    },
}

#[derive(Subcommand)]
enum BragiCmd {
    /// Read-only identification: ping, VID/PID, firmware, mode, layout.
    Probe,
    /// Show a solid colour, then restore hardware mode.
    Color {
        color: String,
        #[arg(long, default_value_t = 3.0)]
        seconds: f32,
    },
    /// Run an effect for a while, then restore hardware mode.
    Effect {
        #[arg(value_enum)]
        effect: EffectArg,
        #[arg(long, default_value_t = 10.0)]
        seconds: f32,
        #[arg(long, default_value_t = 30)]
        fps: u32,
    },
    /// Light keys one after another (per-key mapping check).
    KeyWalk {
        #[arg(long, default_value_t = 150)]
        ms_per_key: u64,
    },
    /// Light named keys, e.g. `Esc=#ffffff "Num 5=#ff0000"`; others stay dark.
    Keys {
        assignments: Vec<String>,
        #[arg(long, default_value_t = 15.0)]
        seconds: f32,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum EffectArg {
    Rainbow,
    Breathing,
    Red,
}

impl EffectArg {
    fn spec(self) -> EffectSpec {
        match self {
            EffectArg::Rainbow => EffectSpec::RainbowWave {
                speed: 0.3,
                scale: 1.0,
            },
            EffectArg::Breathing => EffectSpec::Breathing {
                color: Rgb::new(0, 155, 222),
                period_ms: 3000,
            },
            EffectArg::Red => EffectSpec::Solid { color: Rgb::RED },
        }
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().cmd {
        Cmd::Discover { json, all } => discover(json, all),
        Cmd::DemoVirtual { effect, frames } => demo_virtual(effect, frames),
        Cmd::Bragi {
            cmd,
            pid,
            pipelined,
        } => {
            let pid =
                u16::from_str_radix(pid.trim_start_matches("0x"), 16).context("invalid --pid")?;
            bragi(cmd, pid, pipelined)
        }
        Cmd::Ctl { method, params } => ctl(&method, params.as_deref()),
        Cmd::Cooling(args) => cooling::run(args),
        Cmd::Watch { topics } => watch(&topics),
        Cmd::StopInstalledDaemon { directory } => {
            let expected = directory.join(if cfg!(windows) {
                "freergbd.exe"
            } else {
                "freergbd"
            });
            if !expected.is_absolute() {
                bail!("installation directory must be absolute");
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut requested = false;
            loop {
                match freergb_client::call(
                    "daemon.shutdown_if",
                    serde_json::json!({"expected_executable":expected}),
                ) {
                    Ok(serde_json::Value::Bool(false)) => break,
                    Ok(serde_json::Value::Bool(true)) => {
                        requested = true;
                        if Instant::now() >= deadline {
                            bail!("daemon did not stop; close freeRGB before continuing setup");
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    Err(freergb_client::ClientError::Connect(error))
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                        ) =>
                    {
                        break
                    }
                    Err(error) => return Err(error.into()),
                    Ok(_) => bail!("unexpected daemon shutdown response"),
                }
            }
            // The pipe closes before the process has exited; setup must not
            // continue while freergbd.exe is still running (Restart Manager
            // would then abort the upgrade, Package run 2026-11-05).
            if requested {
                wait_until_unlocked(&expected, Duration::from_secs(15))?;
            }
            Ok(())
        }
        Cmd::LinkLightTest { seconds } => link_light_test(seconds),
        Cmd::ScreenProbe { seconds } => {
            let input = freergb_screen::ScreenInput::start_primary(30)?;
            println!("capturing: {}", input.monitor_name());
            let start = Instant::now();
            let mut changes = 0u32;
            let mut last = input.frame();
            while start.elapsed().as_secs_f32() < seconds {
                std::thread::sleep(Duration::from_millis(5));
                let f = input.frame();
                if f != last {
                    changes += 1;
                    last = f;
                }
            }
            println!(
                "frames: {}x{}, {:.1} distinct frames/s (static screen content shows fewer)",
                last.width,
                last.height,
                f64::from(changes) / f64::from(seconds)
            );
            for gy in 0..4 {
                let row: Vec<String> = (0..8)
                    .map(|gx| {
                        last.sample((gx as f32 + 0.5) / 8.0, (gy as f32 + 0.5) / 4.0)
                            .to_string()
                    })
                    .collect();
                println!("  {}", row.join(" "));
            }
            Ok(())
        }
        Cmd::AudioMeter { seconds } => {
            let input = freergb_audio::AudioInput::start_system_audio()?;
            println!("capturing: {}", input.device_name());
            let start = Instant::now();
            let bar = |v: f32| "#".repeat((v * 10.0).round() as usize);
            let mut max_level = 0.0f32;
            while start.elapsed().as_secs_f32() < seconds {
                std::thread::sleep(Duration::from_millis(250));
                let f = input.features();
                max_level = max_level.max(f.level);
                let bands: Vec<String> =
                    f.bands.iter().map(|&b| format!("{:<10}", bar(b))).collect();
                println!("level {:<10} | {}", bar(f.level), bands.join("|"));
            }
            println!(
                "max level {max_level:.2} ({})",
                if max_level > 0.0 {
                    "audio detected"
                } else {
                    "silence"
                }
            );
            Ok(())
        }
        Cmd::ValidateDevice { file } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let d = freergb_protocols::descriptions::DeviceDescription::parse(
                &text,
                &file.display().to_string(),
            )?;
            println!("OK: {} ({:?}, adapter {})", d.name, d.kind, d.adapter);
            println!(
                "    vid {:04x}, pids {:04x?}, interface {:04x}:{:04x}",
                d.vendor_id, d.product_ids, d.usage_page, d.usage
            );
            println!(
                "    {} LEDs on a {}x{} grid, wire indices {}..={}",
                d.layout.len(),
                d.layout.width,
                d.layout.height,
                d.wire_map.iter().min().unwrap_or(&0),
                d.wire_map.iter().max().unwrap_or(&0)
            );
            println!("    loaded via --user-devices it is treated as experimental.");
            Ok(())
        }
        Cmd::LinkRestore => {
            use freergb_protocols::corsair_bragi::link_hub::LinkHubProbe;
            let info = freergb_hid::find(0x1B1C, 0x0C3F, 0xFF42, 0x0001)?;
            let (before, after) =
                LinkHubProbe::new(HidapiTransport::open(&info)?).restore_hardware_mode()?;
            println!("mode before {before}, after {after}");
            if after != 1 {
                bail!("hub did not confirm hardware mode");
            }
            Ok(())
        }
        Cmd::LinkProbe {
            raw,
            software_window,
        } => link_probe(raw, software_window),
    }
}

fn link_light_test(seconds: f32) -> Result<()> {
    use freergb_protocols::corsair_bragi::link_hub::LinkHubProbe;

    let palette = [
        Rgb::RED,
        Rgb::GREEN,
        Rgb::BLUE,
        Rgb::WHITE,
        Rgb::new(255, 0, 255),
        Rgb::new(255, 255, 0),
    ];
    let info = freergb_hid::find(0x1B1C, 0x0C3F, 0xFF42, 0x0001)?;
    let t = HidapiTransport::open(&info)?;
    let r = LinkHubProbe::new(t).lighting_test(
        |i| palette.get(i).copied().unwrap_or(Rgb::BLACK),
        Duration::from_secs_f32(seconds),
    )?;
    for (i, (d, n)) in r.segments.iter().enumerate() {
        println!(
            "segment {i}: slot {:>2} {:<18} {n:>2} LEDs -> {}",
            d.slot,
            d.model_name().unwrap_or("?"),
            palette.get(i).copied().unwrap_or(Rgb::BLACK)
        );
    }
    println!("frames    {}", r.frames);
    println!("rpm before {:?}", r.rpm_before);
    println!("rpm samples {}", r.rpm_during.len());
    for (i, before) in r.rpm_before.iter().enumerate() {
        let Some(before) = before else { continue };
        let during: Vec<u16> = r
            .rpm_during
            .iter()
            .filter_map(|s| s.get(i).copied().flatten())
            .collect();
        let (min, max) = (
            during.iter().min().copied().unwrap_or(0),
            during.iter().max().copied().unwrap_or(0),
        );
        println!("rpm sensor {i:>2}: before {before:>5}  during min {min:>5} max {max:>5}");
    }
    println!("glitches  {} (isolated bad samples tolerated)", r.glitches);
    if let Some(s) = &r.last_bad_sample {
        println!("last bad  {s:?}");
    }
    if let Some(a) = &r.aborted {
        println!("ABORTED   {a}");
    }
    match r.restored_mode {
        Some(1) => println!("restore   hardware mode verified"),
        other => bail!("hub did NOT confirm hardware mode: {other:?}"),
    }
    Ok(())
}

fn link_probe(show_raw: bool, software_window: bool) -> Result<()> {
    use freergb_protocols::corsair_bragi::link_hub::LinkHubProbe;

    let info = freergb_hid::find(0x1B1C, 0x0C3F, 0xFF42, 0x0001)?;
    let t = HidapiTransport::open(&info)?;
    let s = t.report_sizes();
    eprintln!(
        "opened {} (in {} / out {} bytes, report ids: {})",
        info.product.as_deref().unwrap_or("?"),
        s.input,
        s.output,
        s.uses_report_ids
    );
    let probe = LinkHubProbe::new(t);
    let r = if software_window {
        probe.run_with_software_window()?
    } else {
        probe.run()?
    };

    if show_raw {
        let hex = |b: &[u8]| {
            let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
            b[..end.max(8).min(b.len())]
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (req, resp) in &r.raw {
            println!("> {}\n< {}", hex(req), hex(resp));
        }
    }
    println!("vid       {:#06x}", r.vid);
    println!("pid       {:#06x}", r.pid);
    println!("firmware  {}", r.firmware);
    println!(
        "mode      {} ({})",
        r.mode,
        match r.mode {
            1 => "hardware",
            2 => "software",
            _ => "unknown",
        }
    );
    match &r.children {
        Ok(c) => {
            println!("children  {}", c.len());
            for d in c {
                let id = &d.id[d.id.len().saturating_sub(8)..];
                println!(
                    "  slot {:>2}  type {:>2}/{}  {:<20} leds {:<4} id …{}",
                    d.slot,
                    d.device_type,
                    d.subtype,
                    d.model_name().unwrap_or("unknown"),
                    d.led_count().map_or("?".into(), |n| n.to_string()),
                    id
                );
            }
        }
        Err(e) => println!("children  error: {e}"),
    }
    match &r.fan_rpm {
        Ok(v) => println!("fan rpm   {v:?}"),
        Err(e) => println!("fan rpm   error: {e}"),
    }
    match &r.temperatures_c {
        Ok(v) => println!("temps °C  {v:?}"),
        Err(e) => println!("temps     error: {e}"),
    }
    if software_window {
        match r.restored_mode {
            Some(1) => println!("restore   hardware mode verified"),
            other => {
                bail!("hub did NOT confirm hardware mode after the software window: {other:?}")
            }
        }
    }
    Ok(())
}

/// Sends one JSON-RPC request to freergbd over the local IPC endpoint.
fn ctl(method: &str, params: Option<&str>) -> Result<()> {
    let params: serde_json::Value = match params {
        Some(p) => serde_json::from_str(p).context("params must be JSON")?,
        None => serde_json::Value::Null,
    };
    let resp = freergb_client::call_raw(method, params)?;
    println!("{}", serde_json::to_string_pretty(&resp)?);
    if resp.get("error").is_some() {
        bail!("daemon returned an error");
    }
    Ok(())
}

fn watch(topics: &[String]) -> Result<()> {
    let topics: Vec<&str> = topics.iter().map(String::as_str).collect();
    let mut events = freergb_client::subscribe(&topics, None)?;
    loop {
        if let Some((topic, data)) = events.next_event(Duration::from_secs(60))? {
            println!("{}", serde_json::json!({"topic": topic, "data": data}));
        }
    }
}

fn discover(json: bool, all: bool) -> Result<()> {
    let list = freergb_hid::enumerate()?;
    let rows: Vec<_> = list
        .iter()
        .filter(|i| all || registry::vendor_name(i.vid).is_some())
        .map(|i| {
            let m = registry::match_interface(i.vid, i.pid, i.usage_page, i.usage);
            (i, m)
        })
        .collect();

    if json {
        let v: Vec<_> = rows
            .iter()
            .map(|(i, m)| {
                serde_json::json!({
                    "interface": i,
                    "adapter": m.as_ref().map(|m| m.adapter),
                    "support": m.as_ref().map(|m| format!("{:?}", m.level)),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }

    println!(
        "{:<9} {:>3} {:<11} {:<36} {:<22} SUPPORT",
        "VID:PID", "IF", "UP:U", "PRODUCT", "ADAPTER"
    );
    for (i, m) in rows {
        println!(
            "{:04x}:{:04x} {:>3} {:04x}:{:04x}   {:<36} {:<22} {}",
            i.vid,
            i.pid,
            i.interface,
            i.usage_page,
            i.usage,
            i.product
                .as_deref()
                .unwrap_or("?")
                .chars()
                .take(36)
                .collect::<String>(),
            m.as_ref().map_or("-", |m| m.adapter),
            m.map_or("unknown (not written to)".into(), |m| format!(
                "{:?}",
                m.level
            )),
        );
    }
    Ok(())
}

fn demo_virtual(effect: EffectArg, frames: u32) -> Result<()> {
    let layout = BragiModel::for_pid(0x1BFD)
        .expect("built-in K70 CORE")
        .layout;
    let mut dev = VirtualDevice::new("Virtual K70", layout.clone());
    let log = dev.frame_log();
    dev.connect()?;
    let mut fx = effect.spec().build();
    let mut canvas = Canvas::new(
        usize::from(layout.width) * 4,
        usize::from(layout.height) * 4,
    );
    for n in 0..frames {
        let t = Duration::from_millis(u64::from(n) * 33);
        fx.render(t, &mut canvas);
        let frame = canvas.sample_layout(&layout, Region::FULL);
        dev.push_frame(&frame)?;
        println!(
            "frame {n:>3} t={:>5}ms leds={} first={} checksum={:016x}",
            t.as_millis(),
            frame.len(),
            frame.colors()[0],
            frame.checksum()
        );
    }
    dev.disconnect(Some(Rgb::BLACK))?;
    println!("virtual device received {} frames", log.total());
    Ok(())
}

fn open_bragi(pid: u16) -> Result<BragiDevice<HidapiTransport>> {
    let model =
        BragiModel::for_pid(pid).with_context(|| format!("no Bragi model for PID {pid:04x}"))?;
    let info = freergb_hid::find(0x1B1C, pid, 0xFF42, 0x0001)?;
    let transport = HidapiTransport::open(&info)?;
    let sizes = transport.report_sizes();
    eprintln!(
        "opened {} (in {} / out {} bytes, report ids: {})",
        info.product.as_deref().unwrap_or("?"),
        sizes.input,
        sizes.output,
        sizes.uses_report_ids
    );
    if sizes.output < 16 {
        bail!("implausible output report size {}", sizes.output);
    }
    Ok(BragiDevice::new(transport, model, info.serial))
}

/// Runs `body` with a connected device and always tries to restore hardware
/// mode afterwards, also when `body` fails.
fn with_connected(
    pid: u16,
    pipelined: bool,
    body: impl FnOnce(&mut BragiDevice<HidapiTransport>) -> Result<()>,
) -> Result<()> {
    let mut dev = open_bragi(pid)?;
    dev.set_pipelined(pipelined);
    dev.connect()?;
    eprintln!(
        "connected, scheme {:?}, firmware {:?}",
        dev.scheme(),
        dev.info().firmware
    );
    let result = body(&mut dev);
    let restore = dev.disconnect(None);
    eprintln!(
        "restored hardware mode: {}",
        if restore.is_ok() { "ok" } else { "FAILED" }
    );
    result?;
    restore?;
    Ok(())
}

fn bragi(cmd: BragiCmd, pid: u16, pipelined: bool) -> Result<()> {
    match cmd {
        BragiCmd::Probe => {
            let mut dev = open_bragi(pid)?;
            let r = dev.probe()?;
            println!("vid       {:#06x}", r.vid);
            println!("pid       {:#06x}", r.pid);
            println!("firmware  {}", r.firmware);
            println!(
                "mode      {} ({})",
                r.mode,
                match r.mode {
                    1 => "hardware",
                    2 => "software",
                    _ => "unknown",
                }
            );
            println!("layout    {:?} (1=ANSI, 2=ISO)", r.layout);
            println!("poll rate {:?}", r.polling_rate);
            Ok(())
        }
        BragiCmd::Color { color, seconds } => {
            let c: Rgb = color.parse()?;
            with_connected(pid, pipelined, |dev| {
                let n = dev.layout().len();
                let deadline = Instant::now() + Duration::from_secs_f32(seconds);
                // Re-send periodically like a live engine would.
                while Instant::now() < deadline {
                    dev.push_frame(&freergb_core::Frame::solid(n, c))?;
                    std::thread::sleep(Duration::from_millis(200));
                }
                Ok(())
            })
        }
        BragiCmd::Effect {
            effect,
            seconds,
            fps,
        } => with_connected(pid, pipelined, |dev| {
            let layout = dev.layout().clone();
            let mut fx = effect.spec().build();
            let mut canvas = Canvas::new(
                usize::from(layout.width) * 4,
                usize::from(layout.height) * 4,
            );
            let start = Instant::now();
            let period = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
            let mut frames = 0u32;
            while start.elapsed().as_secs_f32() < seconds {
                let t0 = Instant::now();
                fx.render(start.elapsed(), &mut canvas);
                dev.push_frame(&canvas.sample_layout(&layout, Region::FULL))?;
                frames += 1;
                if let Some(rest) = period.checked_sub(t0.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            eprintln!(
                "{frames} frames in {:.1}s ({:.1} fps)",
                start.elapsed().as_secs_f32(),
                f64::from(frames) / start.elapsed().as_secs_f64()
            );
            Ok(())
        }),
        BragiCmd::KeyWalk { ms_per_key } => with_connected(pid, pipelined, |dev| {
            let layout = dev.layout().clone();
            for (i, led) in layout.leds.iter().enumerate() {
                let mut f = freergb_core::Frame::solid(layout.len(), Rgb::new(0, 0, 40));
                f.colors_mut()[i] = Rgb::WHITE;
                dev.push_frame(&f)?;
                println!("{:>3} {}", i, led.name);
                std::thread::sleep(Duration::from_millis(ms_per_key));
            }
            Ok(())
        }),
        BragiCmd::Keys {
            assignments,
            seconds,
        } => {
            let layout = BragiModel::for_pid(pid)
                .with_context(|| format!("no Bragi model for PID {pid:04x}"))?
                .layout;
            let mut frame = freergb_core::Frame::solid(layout.len(), Rgb::BLACK);
            for a in &assignments {
                let (name, color) = a
                    .rsplit_once('=')
                    .with_context(|| format!("expected NAME=#rrggbb, got {a:?}"))?;
                let idx = layout
                    .index_of(name)
                    .with_context(|| format!("unknown key {name:?}"))?;
                frame.colors_mut()[idx] = color.parse()?;
            }
            with_connected(pid, pipelined, |dev| {
                let deadline = Instant::now() + Duration::from_secs_f32(seconds);
                while Instant::now() < deadline {
                    dev.push_frame(&frame)?;
                    std::thread::sleep(Duration::from_millis(200));
                }
                Ok(())
            })
        }
    }
}

/// Waits until `executable` is no longer running. Windows denies write
/// access to the image of a running process, so a successful write-open
/// (nothing is written) means the process has exited. Without write
/// permission the open always fails and says nothing about the process; the
/// process list decides then. Elsewhere a stopped pipe is sufficient.
fn wait_until_unlocked(executable: &std::path::Path, limit: Duration) -> Result<()> {
    if !cfg!(windows) || !executable.exists() {
        return Ok(());
    }
    wait_until_stopped(
        executable,
        limit,
        || {
            std::fs::OpenOptions::new()
                .write(true)
                .open(executable)
                .map(drop)
        },
        || image_is_listed(executable),
    )
}

/// Polls `open_for_write` until it proves that `executable` has exited. Only
/// a sharing violation counts as "still running". When access is denied,
/// `is_listed` tells whether a process with that image name exists.
fn wait_until_stopped(
    executable: &std::path::Path,
    limit: Duration,
    mut open_for_write: impl FnMut() -> std::io::Result<()>,
    mut is_listed: impl FnMut() -> std::io::Result<bool>,
) -> Result<()> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let deadline = Instant::now() + limit;
    loop {
        let error = match open_for_write() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => error,
        };
        let denied = error.kind() == std::io::ErrorKind::PermissionDenied;
        if denied && matches!(is_listed(), Ok(false)) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                bail!("daemon is still running; close freeRGB before continuing setup");
            }
            let hint = if denied {
                "; close freeRGB or retry with write access to the installation directory"
            } else {
                ""
            };
            bail!(
                "cannot confirm that the daemon has stopped: opening {} for writing failed: {error}{hint}",
                executable.display()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Whether any process, of any user, has the image name of `executable`.
/// `tasklist` does not report paths, so a copy running from another directory
/// also counts.
#[cfg(windows)]
fn image_is_listed(executable: &std::path::Path) -> std::io::Result<bool> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let tasklist = std::path::Path::new(&root).join("System32\\tasklist.exe");
    let out = std::process::Command::new(tasklist)
        .args(["/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let name = executable.file_name().unwrap_or_default().to_string_lossy();
    if !out.status.success() {
        return Err(std::io::Error::other("tasklist failed"));
    }
    tasklist_contains(&String::from_utf8_lossy(&out.stdout), &name)
        .ok_or_else(|| std::io::Error::other("tasklist returned no processes"))
}

#[cfg(not(windows))]
fn image_is_listed(_executable: &std::path::Path) -> std::io::Result<bool> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Looks for `name` in `tasklist /FO CSV /NH` output. `None` when the output
/// lists no process at all and therefore proves nothing.
#[cfg(any(windows, test))]
fn tasklist_contains(output: &str, name: &str) -> Option<bool> {
    let mut names = output
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split_once('"'))
        .map(|(name, _)| name)
        .peekable();
    names.peek()?;
    Some(names.any(|listed| listed.eq_ignore_ascii_case(name)))
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[test]
    fn unlocked_or_missing_executables_do_not_wait() {
        let dir = std::env::temp_dir().join(format!("freergb-unlock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("freergbd.exe");
        std::fs::write(&file, b"not running").unwrap();
        let started = Instant::now();
        wait_until_unlocked(&file, Duration::from_secs(5)).unwrap();
        wait_until_unlocked(&dir.join("missing.exe"), Duration::from_secs(5)).unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_running_image_blocks_until_the_limit() {
        // This test binary is running, so its image is locked.
        let me = std::env::current_exe().unwrap();
        let started = Instant::now();
        let error = wait_until_unlocked(&me, Duration::from_millis(300)).unwrap_err();
        assert!(error.to_string().contains("still running"), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(300));
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_image_that_is_not_running_is_not_reported_as_running() {
        // Read-only stands in for a directory the user may not write to: both
        // fail the write-open with "access denied" (issue #5).
        let dir = std::env::temp_dir().join(format!("freergb-readonly-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("freergb-stop-test-image.exe");
        std::fs::write(&file, b"not running").unwrap();
        let writable = std::fs::metadata(&file).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&file, read_only).unwrap();
        let result = wait_until_unlocked(&file, Duration::from_millis(300));
        std::fs::set_permissions(&file, writable).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        result.unwrap();
    }

    fn stop_result(
        open_error: impl Fn() -> std::io::Error,
        listed: impl Fn() -> std::io::Result<bool>,
    ) -> Result<()> {
        wait_until_stopped(
            std::path::Path::new("freergbd.exe"),
            Duration::ZERO,
            || Err(open_error()),
            listed,
        )
    }

    fn access_denied() -> std::io::Error {
        std::io::ErrorKind::PermissionDenied.into()
    }

    #[test]
    fn denied_access_without_a_process_means_stopped() {
        stop_result(access_denied, || Ok(false)).unwrap();
    }

    #[test]
    fn denied_access_is_reported_as_such_when_the_state_is_unknown() {
        for listed in [Some(true), None] {
            let error = stop_result(access_denied, || {
                listed.ok_or_else(|| std::io::Error::other("no process list"))
            })
            .unwrap_err()
            .to_string();
            assert!(error.contains("cannot confirm"), "{error}");
            assert!(!error.contains("still running"), "{error}");
        }
    }

    #[test]
    fn a_sharing_violation_means_still_running() {
        let error = stop_result(
            || std::io::Error::from_raw_os_error(32),
            || panic!("the process list is not needed"),
        )
        .unwrap_err();
        assert!(error.to_string().contains("still running"), "{error}");
    }

    #[test]
    fn tasklist_output_is_matched_by_image_name() {
        let out = "\"System\",\"4\",\"Services\",\"0\",\"10 K\"\r\n\
                   \"FreeRGBd.exe\",\"5000\",\"Console\",\"1\",\"21 K\"\r\n";
        assert_eq!(tasklist_contains(out, "freergbd.exe"), Some(true));
        assert_eq!(tasklist_contains(out, "freergb.exe"), Some(false));
        assert_eq!(tasklist_contains("ERROR: failed\r\n", "x.exe"), None);
    }
}
