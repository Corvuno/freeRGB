//! RAM sticks, through a separate helper (docs/RAM_LIGHTING.md).
//!
//! The memory bus needs administrator rights, which freeRGB does not have. The
//! helper has them, does the hardware access and understands nothing but
//! finding sticks, showing colours and handing the sticks back. It speaks one
//! line of text each way over a local pipe. Without the helper nothing happens.
use crate::{lock, SharedEngine};
use freergb_core::{Frame, Led, LedLayout, Rgb};
use freergb_device_api::{
    check_frame, DeviceError, DeviceId, DeviceInfo, DeviceKind, DeviceStatus, RgbDevice,
    TransportError,
};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const PREFIX: &str = "ram:";
/// The bus is slow and shared with sensors, so sticks get fewer frames.
const FRAME_TIME: Duration = Duration::from_millis(40);
/// The helper takes a longer silence for a PC that slept.
const ALIVE: Duration = Duration::from_secs(1);
/// A helper that takes longer hangs. Finding the sticks may take a while.
const HELLO_TIMEOUT: Duration = Duration::from_secs(20);
const TIMEOUT: Duration = Duration::from_secs(4);
/// Longest answer accepted.
const MAX_ANSWER: usize = 1024;
/// Sticks that vanish this often within `LOSS_WINDOW` are left alone.
const MAX_LOSSES: usize = 5;
/// Sticks seldom appear, and an address only changes when a program does it.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// Other programs come and go; this look stays off the bus.
const LOOK_AGAIN_BUSY: Duration = Duration::from_secs(15);
const LOSS_WINDOW: Duration = Duration::from_secs(600);

pub fn is_device(id: &DeviceId) -> bool {
    id.0.starts_with(PREFIX)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum State {
    /// The helper is not installed or not running.
    #[default]
    NoHelper,
    Connected,
    /// The helper found no RAM lighting it knows.
    NoSticks,
    /// The sticks share one address and the helper may not separate them.
    Shared,
    /// Other lighting programs are running.
    Busy(String),
    /// The sticks stopped answering, as after sleep. Looked for again.
    Lost,
    /// An error. Not tried again until freeRGB is restarted.
    Stopped(String),
}

#[derive(Default)]
struct Status {
    state: State,
    losses: Vec<Instant>,
    /// When to look again. Every look is traffic on the bus.
    next: Option<Instant>,
}

impl Status {
    fn set(&mut self, state: State) {
        self.next = match state {
            State::NoSticks | State::Shared => Some(LOOK_AGAIN),
            State::Busy(_) => Some(LOOK_AGAIN_BUSY),
            _ => None,
        }
        .map(|wait| Instant::now() + wait);
        if state == State::Lost {
            self.losses.retain(|at| at.elapsed() < LOSS_WINDOW);
            self.losses.push(Instant::now());
            if self.losses.len() >= MAX_LOSSES {
                return self.set(State::Stopped("the sticks keep vanishing".into()));
            }
        }
        if state != self.state {
            match &state {
                State::Stopped(why) => tracing::warn!(why, "RAM lighting stopped"),
                other => tracing::info!(state = ?other, "RAM lighting"),
            }
            self.state = state;
        }
    }
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct Ram {
    allowed: bool,
    status: Arc<Mutex<Status>>,
}

impl Ram {
    /// Hardware access is permitted.
    pub fn allow(&mut self) {
        self.allowed = true;
    }

    /// `ram.get`.
    pub fn view(&self) -> Value {
        let (state, detail) = match &guard(&self.status).state {
            State::NoHelper => ("no_helper", None),
            State::Connected => ("connected", None),
            State::NoSticks => ("no_sticks", None),
            State::Shared => ("shared_address", None),
            State::Busy(programs) => ("busy", Some(programs.clone())),
            State::Lost => ("lost", None),
            State::Stopped(why) => ("stopped", Some(why.clone())),
        };
        json!({"available": self.allowed, "state": state, "detail": detail})
    }
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// The conversation with the helper, shared by all sticks. The helper hands
/// the sticks back when the last of them is dropped.
struct Link {
    /// `None` once anything went wrong.
    talk: Option<Talk>,
    status: Arc<Mutex<Status>>,
}

/// A pipe has no time limit of its own, so a thread waits for the answers and
/// a helper that hangs never holds up freeRGB. Dropping this ends the thread,
/// which closes the pipe.
struct Talk {
    lines: Sender<String>,
    answers: Receiver<std::io::Result<String>>,
}

impl Talk {
    fn start(mut stream: Box<dyn Stream>) -> std::io::Result<Self> {
        let (lines, asked) = channel::<String>();
        let (answered, answers) = channel();
        std::thread::Builder::new()
            .name("ram-lights".into())
            .spawn(move || {
                for line in asked {
                    if answered.send(exchange(stream.as_mut(), &line)).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { lines, answers })
    }

    /// `None` when no answer came in time.
    fn ask(&self, line: &str, wait: Duration) -> Option<std::io::Result<String>> {
        if self.lines.send(line.into()).is_err() {
            return Some(Err(std::io::ErrorKind::BrokenPipe.into()));
        }
        self.answers.recv_timeout(wait).ok()
    }
}

impl Link {
    /// Sends one line and returns the answer if it is a good one.
    fn ask(&mut self, line: &str, wait: Duration) -> Result<String, TransportError> {
        let talk = self.talk.as_ref().ok_or(TransportError::Disconnected)?;
        let state = match talk.ask(line, wait) {
            Some(Ok(answer)) => {
                let (word, rest) = answer.split_once(' ').unwrap_or((&answer, ""));
                match word {
                    "ok" | "sticks" => return Ok(answer),
                    "none" => State::NoSticks,
                    "shared" => State::Shared,
                    "busy" => State::Busy(rest.into()),
                    "lost" => State::Lost,
                    "stopped" => State::Stopped(rest.into()),
                    _ => State::Stopped(format!("the helper answered {word:?}")),
                }
            }
            // The helper was closed or replaced.
            Some(Err(_)) => State::NoHelper,
            None => State::Stopped("the helper does not answer".into()),
        };
        self.talk = None;
        guard(&self.status).set(state);
        Err(TransportError::Disconnected)
    }
}

fn exchange(stream: &mut dyn Stream, line: &str) -> std::io::Result<String> {
    stream.write_all(format!("{line}\n").as_bytes())?;
    let mut answer = Vec::new();
    let mut byte = [0];
    while answer.len() < MAX_ANSWER {
        stream.read_exact(&mut byte)?;
        if byte[0] == b'\n' {
            return String::from_utf8(answer).map_err(std::io::Error::other);
        }
        answer.push(byte[0]);
    }
    Err(std::io::Error::other("answer too long"))
}

/// Opens the pipe. The helper only runs while freeRGB needs it, so it may have
/// to be started first; its installer allows that without administrator rights.
#[cfg(windows)]
fn open() -> std::io::Result<Box<dyn Stream>> {
    use std::io::ErrorKind::NotFound;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    static TRIED: Mutex<Option<Instant>> = Mutex::new(None);
    match open_pipe() {
        Err(error) if error.kind() == NotFound => {}
        other => return other,
    }
    {
        let mut tried = guard(&TRIED);
        if tried.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
            return Err(NotFound.into());
        }
        *tried = Some(Instant::now());
    }
    let started = std::process::Command::new("sc.exe")
        .args(["start", "FreeRgbRam"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !started.status.success() {
        // Without a running service there is nothing to talk to.
        return Err(NotFound.into());
    }
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        match open_pipe() {
            Err(error) if error.kind() == NotFound => {}
            other => return other,
        }
    }
    Err(NotFound.into())
}

#[cfg(windows)]
fn open_pipe() -> std::io::Result<Box<dyn Stream>> {
    use std::os::windows::fs::OpenOptionsExt;
    /// Read and write, without the right to add a pipe of the same name that
    /// `write` alone would ask for and the helper refuses.
    const READ_WRITE: u32 = 0x0012_019B;
    /// The other side may see who we are, not act in our name.
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .access_mode(READ_WRITE)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(r"\\.\pipe\freergb-ram-1")
        .map(|pipe| Box::new(pipe) as Box<dyn Stream>)
}

#[cfg(not(windows))]
fn open() -> std::io::Result<Box<dyn Stream>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Says hello and returns the sticks, or records why there are none.
fn connect(stream: Box<dyn Stream>, status: &Arc<Mutex<Status>>) -> Vec<StickDevice> {
    let Ok(talk) = Talk::start(stream) else {
        return Vec::new();
    };
    let mut link = Link {
        talk: Some(talk),
        status: status.clone(),
    };
    let Ok(answer) = link.ask("hello 1", HELLO_TIMEOUT) else {
        return Vec::new();
    };
    let Some(sticks) = parse_sticks(&answer) else {
        guard(status).set(State::Stopped("the helper's answer is unclear".into()));
        return Vec::new();
    };
    let link = Arc::new(Mutex::new(link));
    guard(status).set(State::Connected);
    (1..)
        .zip(sticks)
        .map(|(number, (address, leds))| StickDevice::new(number, address, leds, link.clone()))
        .collect()
}

/// `sticks 71:8 73:8`
fn parse_sticks(answer: &str) -> Option<Vec<(u8, u16)>> {
    let mut sticks = Vec::new();
    for word in answer.strip_prefix("sticks ")?.split(' ') {
        let (address, leds) = word.split_once(':')?;
        let stick = (u8::from_str_radix(address, 16).ok()?, leds.parse().ok()?);
        if !(1..=10).contains(&stick.1) || sticks.iter().any(|(a, _)| *a == stick.0) {
            return None;
        }
        sticks.push(stick);
    }
    Some(sticks)
}

/// Adds the sticks if the helper is there, or removes them while `blocked`.
pub fn sync(engine: &SharedEngine, blocked: bool) {
    sync_with(engine, blocked, open);
}

fn sync_with(
    engine: &SharedEngine,
    blocked: bool,
    open: impl FnOnce() -> std::io::Result<Box<dyn Stream>>,
) {
    let status = {
        let mut e = lock(engine);
        if !e.ram.allowed || blocked || e.lighting_paused() {
            e.remove_devices(is_device);
            return;
        }
        e.prune_finished();
        if e.device_ids().iter().any(is_device) {
            return;
        }
        e.ram.status.clone()
    };
    {
        let status = guard(&status);
        let wait = status.next.is_some_and(|next| Instant::now() < next);
        if wait || matches!(status.state, State::Stopped(_)) {
            return;
        }
    }
    // Looking takes a moment; the engine is not locked meanwhile.
    let Ok(stream) = open() else {
        guard(&status).set(State::NoHelper);
        return;
    };
    let sticks = connect(stream, &status);
    let mut e = lock(engine);
    if e.lighting_paused() {
        return;
    }
    for stick in sticks {
        e.add_device(Box::new(stick));
    }
}

struct StickDevice {
    info: DeviceInfo,
    layout: LedLayout,
    address: u8,
    link: Arc<Mutex<Link>>,
    connected: bool,
    asked: Instant,
}

impl StickDevice {
    fn new(number: u16, address: u8, leds: u16, link: Arc<Mutex<Link>>) -> Self {
        let lights = (0..leds)
            .map(|i| Led {
                name: format!("LED {}", i + 1),
                pos: (0, i),
            })
            .collect();
        Self {
            info: DeviceInfo {
                // The address follows the memory slot, so places and effects
                // stay with the same stick.
                id: DeviceId(format!("{PREFIX}{address:02x}")),
                name: format!("RAM stick {number}"),
                vendor: "ENE".into(),
                kind: DeviceKind::Memory,
                usb_vid: None,
                usb_pid: None,
                serial: None,
                firmware: None,
            },
            // One column, as the sticks stand on the board.
            layout: LedLayout::new(1, leds, lights).unwrap_or_else(|_| LedLayout::strip(leds)),
            address,
            link,
            connected: false,
            asked: Instant::now(),
        }
    }

    fn ask(&mut self, line: &str) -> Result<(), DeviceError> {
        self.asked = Instant::now();
        let result = guard(&self.link).ask(line, TIMEOUT);
        self.connected = result.is_ok();
        Ok(result.map(|_| ())?)
    }
}

impl RgbDevice for StickDevice {
    fn poll(&mut self) -> Result<(), DeviceError> {
        if self.asked.elapsed() >= ALIVE {
            self.ask("alive")?;
        }
        Ok(())
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn connect(&mut self) -> Result<(), DeviceError> {
        self.ask("alive")
    }

    fn layout(&self) -> &LedLayout {
        &self.layout
    }

    fn push_frame(&mut self, frame: &Frame) -> Result<(), DeviceError> {
        check_frame(&self.layout, frame)?;
        // Waiting here makes the engine skip frames, never the last one.
        std::thread::sleep(FRAME_TIME.saturating_sub(self.asked.elapsed()));
        let mut line = format!("light {:02x} ", self.address);
        for Rgb { r, g, b } in frame.colors() {
            let _ = write!(line, "{r:02x}{g:02x}{b:02x}");
        }
        self.ask(&line)
    }

    fn status(&self) -> DeviceStatus {
        if self.connected {
            DeviceStatus::Connected
        } else {
            DeviceStatus::Disconnected
        }
    }

    fn disconnect(&mut self, final_color: Option<Rgb>) -> Result<(), DeviceError> {
        if !self.connected {
            return Ok(());
        }
        if let Some(color) = final_color {
            self.push_frame(&Frame::solid(self.layout.len(), color))?;
        }
        let result = self.ask(&format!("release {:02x}", self.address));
        self.connected = false;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use freergb_effects::EffectSpec;

    /// The helper's side: answers from a script by the first word asked.
    struct Helper {
        log: Arc<Mutex<Vec<String>>>,
        answer: fn(&str) -> &'static str,
        input: Vec<u8>,
        output: std::collections::VecDeque<u8>,
    }
    impl Write for Helper {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.input.extend_from_slice(data);
            while let Some(end) = self.input.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.input.drain(..=end).collect();
                let line = String::from_utf8(line).unwrap().trim_end().to_owned();
                let answer = (self.answer)(&line);
                self.log.lock().unwrap().push(line);
                self.output.extend(answer.bytes().chain(*b"\n"));
            }
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Read for Helper {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let n = buffer.len().min(self.output.len());
            for byte in &mut buffer[..n] {
                *byte = self.output.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    type Log = Arc<Mutex<Vec<String>>>;

    fn helper(answer: fn(&str) -> &'static str) -> (Box<dyn Stream>, Log) {
        let log = Log::default();
        let helper = Helper {
            log: log.clone(),
            answer,
            input: Vec::new(),
            output: Default::default(),
        };
        (Box::new(helper), log)
    }

    fn good(line: &str) -> &'static str {
        if line == "hello 1" {
            "sticks 71:8 73:8"
        } else {
            "ok"
        }
    }

    fn engine() -> SharedEngine {
        let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
        engine.ram.allow();
        Arc::new(Mutex::new(engine))
    }

    fn state(engine: &SharedEngine) -> String {
        lock(engine).ram.view()["state"].as_str().unwrap().into()
    }

    fn until(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn sticks_appear_light_up_and_are_handed_back() {
        let e = engine();
        let (stream, log) = helper(good);
        sync_with(&e, false, || Ok(stream));
        assert_eq!(state(&e), "connected");
        let ids: Vec<String> = lock(&e)
            .device_ids()
            .iter()
            .map(|id| id.0.clone())
            .collect();
        assert_eq!(ids, ["ram:71", "ram:73"]);
        let red = format!("light 73 {}", "ff0000".repeat(8));
        until(|| {
            lock(&e).tick(Instant::now());
            guard(&log).contains(&red)
        });
        // A second look while they are there does not open the pipe again.
        sync_with(&e, false, || panic!("opened twice"));
        lock(&e).set_lighting_paused(true);
        assert!(lock(&e).device_ids().is_empty());
        let log = guard(&log);
        assert!(log.contains(&"release 71".into()) && log.contains(&"release 73".into()));
    }

    #[test]
    fn nothing_is_opened_without_permission_or_beside_other_programs() {
        let e = Arc::new(Mutex::new(Engine::new(
            EffectSpec::Solid { color: Rgb::RED },
            30,
        )));
        sync_with(&e, false, || panic!("started with --no-hardware"));
        sync_with(&engine(), true, || panic!("another lighting program runs"));
    }

    #[test]
    fn an_error_is_final_and_other_answers_are_tried_again() {
        for (answer, name) in [
            (
                (|_| "busy LightingService.exe") as fn(&str) -> &'static str,
                "busy",
            ),
            (|_| "shared", "shared_address"),
            (|_| "none", "no_sticks"),
        ] {
            let e = engine();
            sync_with(&e, false, || Ok(helper(answer).0));
            assert_eq!(state(&e), name);
            sync_with(&e, false, || panic!("looked again at once"));
            guard(&lock(&e).ram.status).next = None;
            sync_with(&e, false, || Ok(helper(good).0));
            assert_eq!(state(&e), "connected");
        }
        let e = engine();
        sync_with(&e, false, || Ok(helper(|_| "stopped bus error").0));
        assert_eq!(lock(&e).ram.view()["detail"], "bus error");
        sync_with(&e, false, || panic!("tried again after an error"));
    }

    #[test]
    fn lost_sticks_are_looked_for_again_but_not_forever() {
        fn vanishing(line: &str) -> &'static str {
            match line {
                "hello 1" => "sticks 71:8",
                _ => "lost",
            }
        }
        let e = engine();
        for round in 1..=MAX_LOSSES {
            sync_with(&e, false, || Ok(helper(vanishing).0));
            let expected = if round < MAX_LOSSES {
                "lost"
            } else {
                "stopped"
            };
            until(|| state(&e) == expected);
            // The worker ends a moment after its device failed.
            until(|| {
                let mut e = lock(&e);
                e.prune_finished();
                e.device_ids().is_empty()
            });
        }
        sync_with(&e, false, || panic!("still trying"));
    }

    #[test]
    fn a_helper_that_hangs_does_not_hold_up_freergb() {
        struct Hangs;
        impl Write for Hangs {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl Read for Hangs {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_secs(60));
                Ok(0)
            }
        }
        let status = Arc::<Mutex<Status>>::default();
        let mut link = Link {
            talk: Some(Talk::start(Box::new(Hangs)).unwrap()),
            status: status.clone(),
        };
        let start = Instant::now();
        assert!(link.ask("alive", Duration::from_millis(50)).is_err());
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(matches!(guard(&status).state, State::Stopped(_)));
    }

    #[test]
    fn odd_answers_are_not_trusted() {
        for bad in [
            "sticks",
            "sticks 71",
            "sticks 71:0",
            "sticks 71:99",
            "sticks 71:8 71:8",
        ] {
            assert_eq!(parse_sticks(bad), None, "{bad}");
        }
        let (mut stream, _) = helper(|_| "");
        assert_eq!(exchange(stream.as_mut(), "alive").unwrap(), "");
    }
}
