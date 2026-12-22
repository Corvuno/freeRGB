//! One TCP session with an OpenRGB server.
//!
//! A reader thread owns all incoming data: replies, list updates and the
//! periodic liveness check. Device workers only write, whole packets at a
//! time. A session never reconnects; the owner opens a new [`Link`].
//!
//! Before protocol 6 controllers are addressed by list position. After the
//! server announces a new list, nothing is written until the list was read
//! again, so colours cannot reach a controller that moved.
use crate::wire::{self, id, Controller, Header, HEADER_LEN};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CONNECT: Duration = Duration::from_secs(2);
const REPLY: Duration = Duration::from_secs(3);
/// Servers without versioning never answer the version request.
const VERSION_REPLY: Duration = Duration::from_secs(1);
const WRITE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(100);
/// Pause between the first announcement of a burst and reading the list.
const SETTLE: Duration = Duration::from_millis(300);
const CHECK_EVERY: Duration = Duration::from_secs(5);

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("no OpenRGB SDK server answers on port {0}")]
    Unreachable(u16),
    #[error("OpenRGB closed the connection")]
    Closed,
    #[error("OpenRGB does not answer")]
    Timeout,
    #[error("connection to OpenRGB failed: {0}")]
    Io(String),
    #[error("unexpected data from OpenRGB: {0}")]
    Protocol(#[from] wire::WireError),
    #[error("OpenRGB reports {0} controllers")]
    TooMany(u32),
}

/// What a controller showed when freeRGB first saw it in this session.
#[derive(Debug, Clone)]
pub struct Baseline {
    pub mode: i32,
    pub controller: Arc<Controller>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Stable across restarts of either program; see [`stable_ids`].
    pub id: String,
    pub index: u32,
    pub controller: Arc<Controller>,
    pub baseline: Baseline,
}

/// The controller list as last read.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Changes only when the list really changed.
    pub generation: u64,
    pub since: Instant,
    pub entries: Vec<Entry>,
    /// List positions whose data could not be understood.
    pub unreadable: usize,
}

struct State {
    snapshot: Snapshot,
    /// The server announced a new list that was not read yet.
    stale: bool,
    error: Option<LinkError>,
}

struct Shared {
    writer: Mutex<TcpStream>,
    state: Mutex<State>,
    dead: AtomicBool,
    stop: AtomicBool,
}

impl Shared {
    fn fail(&self, error: LinkError) {
        let mut state = guard(&self.state);
        if !self.dead.swap(true, Ordering::SeqCst) {
            state.error = Some(error);
        }
    }

    fn write(&self, bytes: &[u8]) -> Result<(), LinkError> {
        let mut stream = guard(&self.writer);
        if self.dead.load(Ordering::SeqCst) {
            return Err(LinkError::Closed);
        }
        stream.write_all(bytes).map_err(|e| {
            // Part of the packet may be out: the stream is unusable.
            let error = LinkError::Io(e.to_string());
            let _ = stream.shutdown(Shutdown::Both);
            self.fail(error.clone());
            error
        })
    }
}

/// Outcome of a write that depends on the current list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Yes,
    /// The list is being read again; try later.
    Later,
    /// The list changed; this controller entry no longer applies.
    Outdated,
}

#[derive(Clone)]
pub struct Handle(Arc<Shared>);

impl Handle {
    pub fn is_dead(&self) -> bool {
        self.0.dead.load(Ordering::SeqCst)
    }

    /// Whether list `generation` is still the current one.
    pub fn is_current(&self, generation: u64) -> bool {
        !self.is_dead() && guard(&self.0.state).snapshot.generation == generation
    }

    pub fn send(&self, generation: u64, bytes: &[u8]) -> Result<Sent, LinkError> {
        if self.is_dead() {
            return Err(LinkError::Closed);
        }
        {
            let state = guard(&self.0.state);
            if state.snapshot.generation != generation {
                return Ok(Sent::Outdated);
            }
            if state.stale {
                return Ok(Sent::Later);
            }
        }
        self.0.write(bytes).map(|()| Sent::Yes)
    }
}

pub struct Link {
    shared: Arc<Shared>,
    reader: Option<JoinHandle<()>>,
    version: u32,
}

impl Link {
    /// Connects, agrees on a version and reads the controller list. Blocks for
    /// a few seconds at most per controller.
    pub fn connect(address: SocketAddr, stop: &AtomicBool) -> Result<Self, LinkError> {
        let stream = TcpStream::connect_timeout(&address, CONNECT)
            .map_err(|_| LinkError::Unreachable(address.port()))?;
        let io = |e: std::io::Error| LinkError::Io(e.to_string());
        stream.set_nodelay(true).map_err(io)?;
        stream.set_write_timeout(Some(WRITE)).map_err(io)?;
        stream.set_read_timeout(Some(POLL)).map_err(io)?;
        let shared = Arc::new(Shared {
            writer: Mutex::new(stream.try_clone().map_err(io)?),
            state: Mutex::new(State {
                snapshot: Snapshot {
                    generation: 0,
                    since: Instant::now(),
                    entries: Vec::new(),
                    unreadable: 0,
                },
                stale: true,
                error: None,
            }),
            dead: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let mut session = Session {
            shared: shared.clone(),
            incoming: Incoming {
                stream,
                buffer: Vec::new(),
            },
            version: 0,
            baselines: HashMap::new(),
            update_at: None,
        };
        shared.write(&wire::packet(0, id::SET_CLIENT_NAME, b"freeRGB\0"))?;
        shared.write(&wire::packet(
            0,
            id::PROTOCOL_VERSION,
            &wire::VERSION.to_le_bytes(),
        ))?;
        session.version = match session.reply(id::PROTOCOL_VERSION, 0, VERSION_REPLY, stop) {
            Ok(data) => word(&data)?.min(wire::VERSION),
            Err(LinkError::Timeout) => 0,
            Err(e) => return Err(e),
        };
        session.refresh(stop)?;
        let version = session.version;
        let reader = std::thread::Builder::new()
            .name("openrgb-reader".into())
            .spawn(move || session.run())
            .map_err(io)?;
        Ok(Self {
            shared,
            reader: Some(reader),
            version,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn handle(&self) -> Handle {
        Handle(self.shared.clone())
    }

    /// `None` while a changed list is being read.
    pub fn snapshot(&self) -> Option<Snapshot> {
        let state = guard(&self.shared.state);
        (!state.stale).then(|| state.snapshot.clone())
    }

    /// Why the session ended, if it did.
    pub fn error(&self) -> Option<LinkError> {
        self.shared
            .dead
            .load(Ordering::SeqCst)
            .then(|| guard(&self.shared.state).error.clone())
            .flatten()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Closing only our direction lets the server read everything already
        // sent (the restored modes) before the connection ends.
        let _ = guard(&self.shared.writer).shutdown(Shutdown::Write);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        self.shared.fail(LinkError::Closed);
    }
}

fn word(data: &[u8]) -> Result<u32, LinkError> {
    data.first_chunk::<4>()
        .map(|b| u32::from_le_bytes(*b))
        .ok_or(LinkError::Protocol(wire::WireError::Truncated("reply")))
}

struct Incoming {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Incoming {
    /// Next whole packet; `None` if none is complete yet.
    fn next(&mut self) -> Result<Option<(Header, Vec<u8>)>, LinkError> {
        loop {
            if let Some(head) = self.buffer.first_chunk::<HEADER_LEN>() {
                let header = Header::parse(head)?;
                let end = HEADER_LEN + header.len;
                if self.buffer.len() >= end {
                    let data = self.buffer[HEADER_LEN..end].to_vec();
                    self.buffer.drain(..end);
                    return Ok(Some((header, data)));
                }
            }
            let mut chunk = [0; 16 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(LinkError::Closed),
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(None)
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(LinkError::Io(e.to_string())),
            }
        }
    }
}

struct Session {
    shared: Arc<Shared>,
    incoming: Incoming,
    version: u32,
    baselines: HashMap<String, Baseline>,
    /// When to read the announced list.
    update_at: Option<Instant>,
}

impl Session {
    fn announced(&mut self) {
        guard(&self.shared.state).stale = true;
        // Not pushed back by further announcements: a chatty server must not
        // keep the lights frozen.
        self.update_at
            .get_or_insert_with(|| Instant::now() + SETTLE);
    }

    fn reply(
        &mut self,
        packet: u32,
        device: u32,
        within: Duration,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, LinkError> {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if stop.load(Ordering::SeqCst) {
                return Err(LinkError::Closed);
            }
            match self.incoming.next()? {
                Some((h, data)) if h.packet == packet && h.device == device => return Ok(data),
                Some((h, _)) if h.packet == id::DEVICE_LIST_UPDATED => self.announced(),
                _ => {}
            }
        }
        Err(LinkError::Timeout)
    }

    fn count(&mut self, stop: &AtomicBool) -> Result<u32, LinkError> {
        self.shared
            .write(&wire::packet(0, id::CONTROLLER_COUNT, &[]))?;
        let count = word(&self.reply(id::CONTROLLER_COUNT, 0, REPLY, stop)?)?;
        if count > wire::MAX_CONTROLLERS {
            return Err(LinkError::TooMany(count));
        }
        Ok(count)
    }

    /// Reads the whole list and publishes it. A list that changed meanwhile
    /// stays unpublished; `update_at` then asks for another round.
    fn refresh(&mut self, stop: &AtomicBool) -> Result<(), LinkError> {
        self.update_at = None;
        let mut controllers = Vec::new();
        let mut unreadable = 0;
        for index in 0..self.count(stop)? {
            let wanted = self.version.to_le_bytes();
            let payload: &[u8] = if self.version == 0 { &[] } else { &wanted };
            self.shared
                .write(&wire::packet(index, id::CONTROLLER_DATA, payload))?;
            let data = self.reply(id::CONTROLLER_DATA, index, REPLY, stop)?;
            match Controller::parse(&data, self.version) {
                Ok(c) => controllers.push((index, Arc::new(c))),
                Err(error) => {
                    tracing::warn!(index, %error, "OpenRGB controller not understood");
                    unreadable += 1;
                }
            }
            if self.update_at.is_some() {
                return Ok(());
            }
        }
        let ids = stable_ids(controllers.iter().map(|(_, c)| c.as_ref()));
        let entries: Vec<Entry> = controllers
            .into_iter()
            .zip(ids)
            .map(|((index, controller), id)| {
                let baseline = self
                    .baselines
                    .entry(id.clone())
                    .or_insert_with(|| Baseline {
                        mode: controller.active_mode,
                        controller: controller.clone(),
                    })
                    .clone();
                Entry {
                    id,
                    index,
                    controller,
                    baseline,
                }
            })
            .collect();
        let mut state = guard(&self.shared.state);
        let old = &state.snapshot;
        let same = old.generation > 0
            && old.unreadable == unreadable
            && old.entries.len() == entries.len()
            && old.entries.iter().zip(&entries).all(|(a, b)| {
                a.index == b.index && a.id == b.id && a.controller.same_device(&b.controller)
            });
        if !same {
            state.snapshot = Snapshot {
                generation: old.generation + 1,
                since: Instant::now(),
                entries,
                unreadable,
            };
        }
        state.stale = false;
        Ok(())
    }

    fn run(mut self) {
        let shared = self.shared.clone();
        if let Err(error) = self.serve(&shared.stop) {
            if !shared.stop.load(Ordering::SeqCst) {
                shared.fail(error);
            }
        }
        if shared.stop.load(Ordering::SeqCst) {
            // Drain until the server closes, so unread data does not reset the
            // connection while it still reads our last packets.
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline && self.incoming.next().is_ok() {}
        }
        let _ = self.incoming.stream.shutdown(Shutdown::Both);
    }

    fn serve(&mut self, stop: &AtomicBool) -> Result<(), LinkError> {
        let mut check_at = Instant::now() + CHECK_EVERY;
        while !stop.load(Ordering::SeqCst) {
            if self.shared.dead.load(Ordering::SeqCst) {
                return Err(LinkError::Closed);
            }
            if let Some((header, _)) = self.incoming.next()? {
                if header.packet == id::DEVICE_LIST_UPDATED {
                    self.announced();
                }
            }
            let now = Instant::now();
            if self.update_at.is_some_and(|at| now >= at) {
                self.refresh(stop)?;
                check_at = Instant::now() + CHECK_EVERY;
            } else if now >= check_at {
                // Notices a hung server and, on version 0, list changes.
                let known = {
                    let s = guard(&self.shared.state);
                    s.snapshot.entries.len() + s.snapshot.unreadable
                };
                if self.count(stop)? as usize != known {
                    self.announced();
                }
                check_at = Instant::now() + CHECK_EVERY;
            }
        }
        Ok(())
    }
}

/// Ids that survive restarts and a changed list order: a hash of name, vendor
/// and serial, plus a number for identical devices. The location is left out
/// because bus and path numbers change between boots.
fn stable_ids<'a>(controllers: impl Iterator<Item = &'a Controller>) -> Vec<String> {
    let mut seen: HashMap<u64, u32> = HashMap::new();
    controllers
        .map(|c| {
            let hash = [&c.name, &c.vendor, &c.serial]
                .iter()
                .flat_map(|s| s.bytes().chain([0]))
                .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
                });
            let n = seen.entry(hash).or_default();
            *n += 1;
            format!("openrgb:{hash:016x}:{n}")
        })
        .collect()
}
