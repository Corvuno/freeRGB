//! Shows fixed colours on the parts of one PC, for a photo that tells in which
//! order every part takes red, green and blue.
//!
//! Talks to the ASUS Aura controller itself: effects, saved colour orders,
//! colour depth and brightness play no part. Reads the settings, writes none.
//! freeRGB is closed for the duration and started again afterwards.

use anyhow::{bail, Context, Result};
use freergb_core::{ColorCorrection, Frame, Rgb};
use freergb_device_api::{HidTransport, RgbDevice, TransportError};
use freergb_protocols::asus_aura::AuraDevice;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PIDS: [u16; 5] = [0x18f3, 0x1939, 0x19af, 0x1aa6, 0x1bed];
/// LEDs per addressable header, as in the settings the kit fills in.
const HEADERS: [u16; 4] = [40, 40, 120, 0];
/// Dim enough for a phone camera to keep the colours apart.
const LEVEL: f32 = 0.35;
const PURPLE: Rgb = Rgb::new(115, 63, 249);
/// Ends by itself, so that a forgotten window does not keep the lights.
const LIMIT: Duration = Duration::from_secs(15 * 60);
/// Parts of names of programs and services that control lights.
const LIGHTING: [&str; 14] = [
    "signalrgb",
    "icue",
    "corsair",
    "openrgb",
    "armoury",
    "asus",
    "aura",
    "lighting",
    "aac",
    "rgbfusion",
    "mysticlight",
    "trixx",
    "freergb",
    "wled",
];

const TEXT: &str = "
  freeRGB COLOUR TEST

  Your PC should now show this:

    Graphics card bar   three blocks: RED, GREEN, BLUE
    Graphics card logo  RED
    Cooler ring         three parts: RED, GREEN, BLUE
    Case front strip    three parts: RED, GREEN, BLUE
    Bottom fans         back RED, middle GREEN, front BLUE
    Top fans            front RED, middle GREEN, back BLUE
    Rear fan            WHITE
    Side fans           three versions of the same PURPLE

  It is fine if it looks different. That is what the test is for.

  Take ONE photo of the whole PC, then press Enter here.
";

fn dim(color: Rgb, gamma: f32) -> Rgb {
    let deep = ColorCorrection {
        gamma,
        ..Default::default()
    }
    .apply(color);
    let scale = |v: u8| (f32::from(v) * LEVEL).round() as u8;
    Rgb::new(scale(deep.r), scale(deep.g), scale(deep.b))
}

/// Colours of the addressable headers, one LED after the other.
fn headers() -> Vec<Rgb> {
    let [red, green, blue, white] =
        [Rgb::RED, Rgb::GREEN, Rgb::BLUE, Rgb::WHITE].map(|c| dim(c, 1.0));
    let mut all = Vec::new();
    let mut header = |leds: u16, blocks: &[(usize, Rgb)]| {
        let end = all.len() + usize::from(leds);
        for (count, color) in blocks {
            all.extend(std::iter::repeat_n(*color, *count));
        }
        all.resize(end, Rgb::BLACK);
    };
    let thirds = |n| [(n, red), (n, green), (n, blue)];
    header(HEADERS[0], &[thirds(4), thirds(3)].concat());
    header(HEADERS[1], &[&thirds(10)[..], &[(4, red)]].concat());
    let fans = [
        white,
        red,
        green,
        blue,
        dim(PURPLE, 1.0),
        dim(PURPLE, 1.6),
        dim(PURPLE, 2.2),
        red,
        green,
        blue,
    ];
    header(HEADERS[2], &fans.map(|c| (12, c)));
    all
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Notes every different report that goes out and every answer.
struct Recorder {
    inner: Box<dyn HidTransport>,
    seen: BTreeSet<Vec<u8>>,
    log: Arc<Mutex<String>>,
}

impl Recorder {
    fn note(&self, line: &str) {
        if let Ok(mut log) = self.log.lock() {
            let _ = writeln!(log, "{line}");
        }
    }
}

impl HidTransport for Recorder {
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        let result = self.inner.write(report);
        if self.seen.insert(report.to_vec()) || result.is_err() {
            let error = result.as_ref().err().map(|e| format!(" FAILED: {e}"));
            self.note(&format!("> {}{}", hex(report), error.unwrap_or_default()));
        }
        result
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout: i32) -> Result<usize, TransportError> {
        let count = self.inner.read_timeout(buf, timeout)?;
        if count > 0 {
            self.note(&format!("< {}", hex(&buf[..count.min(buf.len())])));
        }
        Ok(count)
    }
    fn output_report_len(&self) -> usize {
        self.inner.output_report_len()
    }
    fn input_report_len(&self) -> usize {
        self.inner.input_report_len()
    }
}

/// `--simulate`: a controller that answers like firmware AULA3-AR32-0222.
#[derive(Default)]
struct Simulated {
    channel: u8,
    answer: Option<Vec<u8>>,
}

impl HidTransport for Simulated {
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        let mut answer = vec![0; 65];
        answer[0] = 0xec;
        self.answer = match report[1] {
            0x82 => {
                answer[1] = 0x02;
                answer[2..17].copy_from_slice(b"AULA3-AR32-0222");
                Some(answer)
            }
            0xb0 => {
                answer[1] = 0x30;
                (answer[6], answer[31], answer[33]) = (3, 3, 2);
                Some(answer)
            }
            0x31 => {
                self.channel = report[2];
                None
            }
            0xb1 => {
                let types = [0x10, 0x10, 0x10, 0x20, 0x21, 0x22];
                answer[1] = 0x31;
                answer[2] = self.channel;
                answer[3] = types.get(usize::from(self.channel)).copied().unwrap_or(0);
                Some(answer)
            }
            _ => None,
        };
        Ok(65)
    }
    fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> Result<usize, TransportError> {
        let Some(answer) = self.answer.take() else {
            return Ok(0);
        };
        buf[..65].copy_from_slice(&answer);
        Ok(65)
    }
    fn output_report_len(&self) -> usize {
        65
    }
    fn input_report_len(&self) -> usize {
        65
    }
}

fn output(program: &str, args: &[&str]) -> String {
    let mut command = std::process::Command::new(program);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default()
}

/// Lighting programs in `tasklist` output; other programs are not kept.
fn lighting_programs(tasklist: &str) -> BTreeSet<String> {
    tasklist
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split_once('"'))
        .map(|(name, _)| name.to_owned())
        .filter(|name| {
            let name = name.to_lowercase();
            LIGHTING.iter().any(|part| name.contains(part))
        })
        .collect()
}

fn running() -> BTreeSet<String> {
    lighting_programs(&output("tasklist", &["/FO", "CSV", "/NH"]))
}

/// Programs that would paint over the test. Services in the background and
/// freeRGB, which this program closes itself, are only noted in the file.
fn in_the_way(programs: &BTreeSet<String>) -> Vec<&str> {
    let known = [
        "signalrgb.exe",
        "signalrgblauncher.exe",
        "icue.exe",
        "openrgb.exe",
        "armourycrate.exe",
        "lightingservice.exe",
    ];
    programs
        .iter()
        .map(String::as_str)
        .filter(|name| known.contains(&name.to_lowercase().as_str()))
        .collect()
}

fn settings_directory() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("freeRGB"))
}

/// What the lighting settings say now. Nothing else from the state file: it
/// can hold names and addresses.
fn settings(directory: &Path) -> String {
    let read = |name: &str| -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(directory.join(name)).ok()?).ok()
    };
    let mut text = String::new();
    let changed = std::fs::metadata(directory.join("mainboard-rgb.json"))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.elapsed().ok())
        .map(|age| format!("{} minutes ago", age.as_secs() / 60));
    let _ = writeln!(text, "header settings last saved: {changed:?}");
    let headers = read("mainboard-rgb.json").unwrap_or(Value::Null);
    let _ = writeln!(text, "header settings: {headers:#}");
    let state = read("state.json").unwrap_or(Value::Null);
    for key in [
        "effect",
        "brightness",
        "device_effects",
        "device_gamma",
        "device_brightness",
    ] {
        let _ = writeln!(text, "{key}: {}", state[key]);
    }
    text
}

/// The program to start again: `freeRGB.exe` of the try-out folder the running
/// service belongs to, else the launcher next to the service.
fn restart_program(service: &Path) -> Option<PathBuf> {
    let folder = service.parent()?;
    [
        folder.parent()?.join("freeRGB.exe"),
        folder.join("freergb-launcher.exe"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn stop_service(service: &Path) -> Result<()> {
    for _ in 0..50 {
        match freergb_client::call(
            "daemon.shutdown_if",
            json!({ "expected_executable": service }),
        ) {
            Ok(Value::Bool(true)) => std::thread::sleep(Duration::from_millis(200)),
            Err(freergb_client::ClientError::Connect(_)) => return Ok(()),
            _ => break,
        }
    }
    bail!("freeRGB could not be closed. Run Stop in its folder, then start this test again.")
}

fn board(log: Arc<Mutex<String>>, simulate: bool) -> Result<AuraDevice<Recorder>> {
    let (inner, pid): (Box<dyn HidTransport>, u16) = if simulate {
        (Box::<Simulated>::default(), 0x19af)
    } else {
        let info = freergb_hid::enumerate()?
            .into_iter()
            .find(|i| {
                i.vid == 0x0b05
                    && PIDS.contains(&i.pid)
                    && (i.usage_page, i.usage) == (0xff72, 0xa1)
            })
            .context("The light controller of the motherboard was not found.")?;
        let pid = info.pid;
        (Box::new(freergb_hid::HidapiTransport::open(&info)?), pid)
    };
    let recorder = Recorder {
        inner,
        seen: BTreeSet::new(),
        log,
    };
    Ok(AuraDevice::new(recorder, pid, None, HEADERS))
}

/// The whole frame: onboard LEDs dark, then the headers.
fn frame(leds: usize) -> Result<Frame> {
    let headers = headers();
    let onboard = leds
        .checked_sub(headers.len())
        .context("The motherboard reports other headers than expected.")?;
    let mut colors = vec![Rgb::BLACK; onboard];
    colors.extend(headers);
    Ok(Frame::from_colors(colors))
}

/// Resolves on Enter, Ctrl+C, closing the window or after [`LIMIT`].
async fn finished() -> &'static str {
    let (send, enter) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
            let _ = send.send(());
        } else {
            // No input at all: only the other ways out are left.
            std::mem::forget(send);
        }
    });
    #[cfg(windows)]
    let closed = async {
        match tokio::signal::windows::ctrl_close() {
            Ok(mut close) => {
                close.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(windows))]
    let closed = std::future::pending::<()>();
    tokio::select! {
        _ = enter => "Enter",
        _ = tokio::signal::ctrl_c() => "Ctrl+C",
        () = closed => "window closed",
        () = tokio::time::sleep(LIMIT) => "time limit",
    }
}

/// Shows the colours until the user is done; the board is released either way.
fn show(device: &mut AuraDevice<Recorder>) -> Result<&'static str> {
    device.connect()?;
    let result = frame(device.layout().len()).and_then(|frame| {
        device.push_frame(&frame)?;
        println!("{TEXT}");
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let done = finished();
                tokio::pin!(done);
                loop {
                    tokio::select! {
                        how = &mut done => return Ok(how),
                        () = tokio::time::sleep(Duration::from_millis(33)) => device.push_frame(&frame)?,
                    }
                }
            })
    });
    let released = device.disconnect(None);
    let how = result?;
    released?;
    Ok(how)
}

fn wait_for_enter() {
    let _ = std::io::stdin().read_line(&mut String::new());
}

fn main() {
    let simulate = std::env::args().any(|arg| arg == "--simulate");
    let service = output(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            "(Get-Process freergbd -ErrorAction SilentlyContinue | Select-Object -First 1).Path",
        ],
    );
    let service = Some(PathBuf::from(service.trim())).filter(|path| path.is_file());

    let mut programs = running();
    let mut report = format!("freeRGB colour test 1\nservice: {service:?}\n");
    let _ = writeln!(report, "lighting programs at the start: {programs:?}");
    if !in_the_way(&programs).is_empty() {
        println!(
            "\n  These also control your lights: {}",
            in_the_way(&programs).join(", ")
        );
        println!("  Close them, also next to the clock, then press Enter.");
        wait_for_enter();
        programs = running();
        let _ = writeln!(report, "lighting programs during the test: {programs:?}");
    }
    let lighting = output(
        "reg",
        &[
            "query",
            r"HKCU\Software\Microsoft\Lighting",
            "/v",
            "AmbientLightingEnabled",
        ],
    );
    let _ = writeln!(report, "Windows Dynamic Lighting: {:?}", lighting.trim());
    if let Some(directory) = settings_directory() {
        report += &settings(&directory);
    }

    let log = Arc::new(Mutex::new(String::new()));
    let result = service
        .as_deref()
        .map_or(Ok(()), stop_service)
        .and_then(|()| board(log.clone(), simulate))
        .and_then(|mut device| show(&mut device));
    let _ = writeln!(report, "end: {result:?}\nsent (>) and received (<):");
    report += &log.lock().map(|log| log.clone()).unwrap_or_default();

    let restart = service.as_deref().and_then(restart_program);
    if let Some(program) = &restart {
        let _ = std::process::Command::new(program).spawn();
    }
    let file = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("colour-test.txt");
    let saved = std::fs::write(&file, report);
    match result {
        Ok(_) if restart.is_some() => {
            println!("  Done. freeRGB is starting again, with your settings unchanged.")
        }
        Ok(_) => println!("  Done. Your settings are unchanged. Open freeRGB again yourself."),
        Err(error) => println!("  The test stopped: {error}"),
    }
    match saved {
        Ok(()) => println!("  Send the photo and this file: {}", file.display()),
        Err(error) => println!("  The report could not be saved: {error}"),
    }
    println!("  Press Enter to close.");
    wait_for_enter();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_gets_the_colours_the_text_promises() {
        let all = headers();
        assert_eq!(all.len(), 200);
        let (red, green, blue) = (Rgb::new(89, 0, 0), Rgb::new(0, 89, 0), Rgb::new(0, 0, 89));
        // Cooler and strip, then nothing connected.
        assert_eq!([all[0], all[4], all[8]], [red, green, blue]);
        assert_eq!([all[12], all[15], all[18]], [red, green, blue]);
        assert!(all[21..40].iter().all(|c| *c == Rgb::BLACK));
        // Card: bar in three blocks, logo.
        assert_eq!(
            [all[40], all[50], all[60], all[69]],
            [red, green, blue, blue]
        );
        assert!(all[70..74].iter().all(|c| *c == red));
        assert!(all[74..80].iter().all(|c| *c == Rgb::BLACK));
        // Fans: rear, bottom back to front, side bottom to top, top front to back.
        let fan = |n: usize| all[80 + (n - 1) * 12];
        assert_eq!(fan(1), Rgb::new(89, 89, 89));
        assert_eq!([fan(2), fan(3), fan(4)], [red, green, blue]);
        assert_eq!([fan(8), fan(9), fan(10)], [red, green, blue]);
        assert_eq!(fan(5), Rgb::new(40, 22, 87));
        assert!(fan(6).g < fan(5).g && fan(7).g < fan(6).g);
    }

    #[test]
    fn colours_go_out_in_plain_order_and_the_board_is_released() {
        let log = Arc::new(Mutex::new(String::new()));
        let mut device = board(log.clone(), true).unwrap();
        device.connect().unwrap();
        let frame = frame(device.layout().len()).unwrap();
        device.push_frame(&frame).unwrap();
        device.push_frame(&frame).unwrap();
        device.disconnect(None).unwrap();
        let log = log.lock().unwrap().clone();
        // Header 2 starts red, its second block is green; sent once in the log.
        assert_eq!(log.matches("> ec40010014590000").count(), 1);
        for channel in 0..6 {
            assert!(log.contains(&format!("> ec35{channel:02x}0000ff")));
            assert!(log.contains(&format!("> ec35{channel:02x}000004")));
        }
    }

    #[test]
    fn only_lighting_programs_are_kept() {
        let list = "\"SignalRgb.exe\",\"1\"\r\n\"SignalRgbService.exe\",\"2\"\r\n\"diary.exe\",\"3\"\r\n\"freergbd.exe\",\"4\"\r\n";
        let found = lighting_programs(list);
        assert_eq!(found.len(), 3);
        assert!(!found.contains("diary.exe"));
        assert_eq!(in_the_way(&found), ["SignalRgb.exe"]);
    }
}
