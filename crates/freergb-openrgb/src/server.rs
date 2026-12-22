//! An SDK server for programs on this computer (docs/OPENRGB_SERVER.md).
//!
//! It listens on the loopback interface only. What it serves comes from a
//! [`Host`]. Each client keeps the device order it was last told, so an index
//! never moves to another device behind its back.
use crate::wire::{self, id, Controller, Header, HEADER_LEN};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// Name freeRGB's own client sends. Serving it would feed freeRGB's colours
/// back into freeRGB.
pub const OWN_CLIENT: &str = "freeRGB";
pub const MAX_CLIENTS: usize = 16;
/// Far above the largest request (one colour per LED).
const MAX_REQUEST: usize = 512 * 1024;
const WRITE: Duration = Duration::from_secs(1);
const ACCEPT_POLL: Duration = Duration::from_millis(20);
const WATCH: Duration = Duration::from_millis(500);

/// New colours from a client, `[r, g, b]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    All(Vec<[u8; 3]>),
    Zone { zone: u32, colors: Vec<[u8; 3]> },
    Led { index: u32, color: [u8; 3] },
}

/// The devices a server offers. Called from the server's threads.
pub trait Host: Send + Sync + 'static {
    /// Ids of all devices, in list order.
    fn devices(&self) -> Vec<String>;
    /// `None` if the device is gone.
    fn controller(&self, id: &str) -> Option<Controller>;
    fn change(&self, id: &str, change: Change);
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Client {
    stream: TcpStream,
    writer: Mutex<TcpStream>,
    /// Negotiated protocol; 0 until the client asks.
    version: Mutex<u32>,
    name: Mutex<String>,
}

impl Client {
    fn send(&self, device: u32, packet: u32, payload: &[u8]) -> std::io::Result<()> {
        let sent = guard(&self.writer).write_all(&wire::packet(device, packet, payload));
        if sent.is_err() {
            // Part of the packet may be out: the stream is unusable.
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        sent
    }
}

#[derive(Default)]
struct Shared {
    clients: Mutex<Vec<Arc<Client>>>,
    stop: AtomicBool,
}

pub struct Server {
    address: SocketAddr,
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on `127.0.0.1:port`; 0 picks a free port.
    pub fn start(port: u16, host: Arc<dyn Host>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared::default());
        {
            let (shared, host) = (shared.clone(), host.clone());
            std::thread::Builder::new()
                .name("openrgb-watch".into())
                .spawn(move || watch(&shared, host.as_ref()))?;
        }
        let accept = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("openrgb-server".into())
                .spawn(move || accept(&listener, &shared, &host))?
        };
        Ok(Self {
            address,
            shared,
            accept: Some(accept),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The names the connected clients gave themselves.
    pub fn clients(&self) -> Vec<String> {
        guard(&self.shared.clients)
            .iter()
            .map(|c| guard(&c.name).clone())
            .collect()
    }
}

impl Drop for Server {
    /// Frees the port and disconnects everyone. Does not wait for a [`Host`]
    /// call in progress, so it may run while the host is locked.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        for client in guard(&self.shared.clients).iter() {
            let _ = client.stream.shutdown(Shutdown::Both);
        }
    }
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>, host: &Arc<dyn Host>) {
    while !shared.stop.load(Ordering::SeqCst) {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(ACCEPT_POLL);
            continue;
        };
        let client = (|| {
            stream.set_nonblocking(false)?;
            stream.set_nodelay(true)?;
            stream.set_write_timeout(Some(WRITE))?;
            Ok::<_, std::io::Error>(Arc::new(Client {
                writer: Mutex::new(stream.try_clone()?),
                stream,
                version: Mutex::new(0),
                name: Mutex::new(String::new()),
            }))
        })();
        let Ok(client) = client else { continue };
        {
            let mut clients = guard(&shared.clients);
            if clients.len() >= MAX_CLIENTS {
                continue;
            }
            clients.push(client.clone());
        }
        let (shared_client, host) = (shared.clone(), host.clone());
        let spawned = std::thread::Builder::new()
            .name("openrgb-client".into())
            .spawn(move || {
                let _ = serve(&client, &shared_client.stop, host.as_ref());
                let _ = client.stream.shutdown(Shutdown::Both);
                guard(&shared_client.clients).retain(|c| !Arc::ptr_eq(c, &client));
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "OpenRGB client thread");
            guard(&shared.clients).pop();
        }
    }
}

/// Tells clients when the device list changed.
fn watch(shared: &Shared, host: &dyn Host) {
    let mut known = host.devices();
    while !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(WATCH);
        let now = host.devices();
        if now != known {
            known = now;
            let clients = guard(&shared.clients).clone();
            for client in clients {
                if *guard(&client.version) >= 1 {
                    let _ = client.send(0, id::DEVICE_LIST_UPDATED, &[]);
                }
            }
        }
    }
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?
        .first_chunk::<4>()
        .map(|b| u32::from_le_bytes(*b))
}

/// `u16` count followed by that many `[r, g, b, pad]`.
fn colors(data: &[u8], at: usize) -> Option<Vec<[u8; 3]>> {
    let count = data.get(at..)?.first_chunk::<2>()?;
    let count = usize::from(u16::from_le_bytes(*count));
    let bytes = data.get(at + 2..at + 2 + count * 4)?;
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[r, g, b, _]| [*r, *g, *b])
            .collect(),
    )
}

/// Serves one client until it leaves or sends something that is not the
/// protocol, such as a web request.
fn serve(client: &Client, stop: &AtomicBool, host: &dyn Host) -> std::io::Result<()> {
    let mut stream = client.stream.try_clone()?;
    let mut list: Option<Vec<String>> = None;
    while !stop.load(Ordering::SeqCst) {
        let mut head = [0; HEADER_LEN];
        stream.read_exact(&mut head)?;
        let header = Header::parse(&head).map_err(std::io::Error::other)?;
        if header.len > MAX_REQUEST {
            return Err(std::io::Error::other("request too large"));
        }
        let mut data = vec![0; header.len];
        stream.read_exact(&mut data)?;
        let device = header.device;
        let target = |list: &mut Option<Vec<String>>| {
            list.get_or_insert_with(|| host.devices())
                .get(device as usize)
                .cloned()
        };
        let change = match header.packet {
            id::SET_CLIENT_NAME => {
                let name = data.split(|c| *c == 0).next().unwrap_or_default();
                let name: String = String::from_utf8_lossy(name).chars().take(64).collect();
                if name == OWN_CLIENT {
                    return Err(std::io::Error::other("freeRGB must not serve itself"));
                }
                *guard(&client.name) = name;
                None
            }
            id::PROTOCOL_VERSION => {
                *guard(&client.version) = word(&data, 0).unwrap_or(0).min(wire::VERSION);
                client.send(0, header.packet, &wire::VERSION.to_le_bytes())?;
                None
            }
            id::CONTROLLER_COUNT => {
                let devices = host.devices();
                let count = devices.len() as u32;
                list = Some(devices);
                client.send(0, header.packet, &count.to_le_bytes())?;
                None
            }
            id::CONTROLLER_DATA => {
                let version = word(&data, 0).unwrap_or(0).min(wire::VERSION);
                // A vanished device still gets an answer, or the client hangs.
                // An empty block tells it that something is wrong.
                let block = target(&mut list)
                    .and_then(|id| host.controller(&id))
                    .map(|c| c.encode(version))
                    .unwrap_or_default();
                client.send(device, header.packet, &block)?;
                None
            }
            // No profiles and no plugins; clients wait for these answers.
            id::PROFILE_LIST | id::PLUGIN_LIST => {
                client.send(0, header.packet, &[6, 0, 0, 0, 0, 0])?;
                None
            }
            id::UPDATE_LEDS => colors(&data, 4).map(Change::All),
            id::UPDATE_ZONE_LEDS => word(&data, 4)
                .zip(colors(&data, 8))
                .map(|(zone, colors)| Change::Zone { zone, colors }),
            id::UPDATE_SINGLE_LED => word(&data, 0).and_then(|index| {
                let [r, g, b, _] = *data.get(4..)?.first_chunk::<4>()?;
                Some(Change::Led {
                    index,
                    color: [r, g, b],
                })
            }),
            // There is only the Direct mode, and nothing is saved on request.
            _ => None,
        };
        if let Some((change, id)) = change.and_then(|c| Some((c, target(&mut list)?))) {
            host.change(&id, change);
        }
    }
    Ok(())
}
