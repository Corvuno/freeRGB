//! A simulated OpenRGB server on the loopback interface, for tests only.
use crate::wire::{self, id, Controller, Header, Mode, Zone, HEADER_LEN};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A one-strip controller with an active "Rainbow" and a "Direct" mode.
pub fn controller(name: &str, leds: u16) -> Controller {
    let mode = |name: &str, flags, color_mode| Mode {
        name: name.into(),
        flags,
        color_mode,
        raw: Vec::new(),
    };
    Controller {
        kind: 4,
        name: name.into(),
        vendor: "Sim".into(),
        version: "1.0".into(),
        serial: String::new(),
        location: "I2C: sim".into(),
        active_mode: 0,
        modes: vec![
            mode("Rainbow", 1, 0),
            mode("Direct", wire::MODE_PER_LED_COLOR, wire::COLORS_PER_LED),
        ],
        zones: vec![Zone {
            name: "Strip".into(),
            leds: leds.into(),
            matrix: None,
        }],
        leds: (1..=leds).map(|i| format!("LED {i}")).collect(),
        colors: vec![[0; 3]; leds.into()],
    }
}

/// A packet that changes a controller, as the server received it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    CustomMode { index: u32 },
    Colors { index: u32, colors: Vec<[u8; 3]> },
    Mode { index: u32, mode: i32, name: String },
}

#[derive(Default)]
struct State {
    version: u32,
    controllers: Vec<Controller>,
    events: Vec<Event>,
    clients: Vec<TcpStream>,
    names: Vec<String>,
    reads: u32,
    silent: bool,
}

pub struct Server {
    address: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(version: u32, controllers: Vec<Controller>) -> Self {
        Self::start_at(0, version, controllers)
    }

    /// Restarting on a known port simulates a restart of OpenRGB.
    pub fn start_at(port: u16, version: u32, controllers: Vec<Controller>) -> Self {
        let listener = (0..100)
            .find_map(|_| {
                TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                    .map_err(|_| std::thread::sleep(Duration::from_millis(50)))
                    .ok()
            })
            .expect("bind simulated server");
        let address = listener.local_addr().expect("address");
        listener.set_nonblocking(true).expect("non-blocking");
        let state = Arc::new(Mutex::new(State {
            version,
            controllers,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let accept = {
            let (state, stop) = (state.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    if let Ok((stream, _)) = listener.accept() {
                        stream.set_nonblocking(false).expect("blocking");
                        guard(&state)
                            .clients
                            .push(stream.try_clone().expect("clone"));
                        let state = state.clone();
                        std::thread::spawn(move || {
                            let _ = serve(stream, &state);
                        });
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            })
        };
        Self {
            address,
            state,
            stop,
            accept: Some(accept),
        }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn events(&self) -> Vec<Event> {
        guard(&self.state).events.clone()
    }

    pub fn clear_events(&self) {
        guard(&self.state).events.clear();
    }

    pub fn client_names(&self) -> Vec<String> {
        guard(&self.state).names.clone()
    }

    /// How often a controller block was requested.
    pub fn reads(&self) -> u32 {
        guard(&self.state).reads
    }

    pub fn controllers(&self) -> Vec<Controller> {
        guard(&self.state).controllers.clone()
    }

    /// Accepts data but answers nothing any more.
    pub fn hang(&self) {
        guard(&self.state).silent = true;
    }

    /// Replaces the list and, from version 1, tells every client.
    pub fn set_controllers(&self, controllers: Vec<Controller>) {
        guard(&self.state).controllers = controllers;
        self.announce();
    }

    pub fn announce(&self) {
        let mut state = guard(&self.state);
        if state.version > 0 {
            for client in &mut state.clients {
                let _ = client.write_all(&wire::packet(0, id::DEVICE_LIST_UPDATED, &[]));
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        for client in &guard(&self.state).clients {
            let _ = client.shutdown(Shutdown::Both);
        }
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) -> std::io::Result<()> {
    loop {
        let mut head = [0; HEADER_LEN];
        stream.read_exact(&mut head)?;
        let header = Header::parse(&head).map_err(std::io::Error::other)?;
        let mut data = vec![0; header.len];
        stream.read_exact(&mut data)?;
        let mut state = guard(state);
        if state.silent {
            continue;
        }
        let index = header.device as usize;
        let int = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"));
        let reply = match header.packet {
            id::SET_CLIENT_NAME => {
                let name = String::from_utf8_lossy(&data);
                state.names.push(name.trim_end_matches('\0').into());
                None
            }
            id::PROTOCOL_VERSION => (state.version > 0).then(|| state.version.to_le_bytes().into()),
            id::CONTROLLER_COUNT => Some((state.controllers.len() as u32).to_le_bytes().into()),
            id::CONTROLLER_DATA => {
                state.reads += 1;
                let version = if data.is_empty() { 0 } else { int(0) };
                state.controllers.get(index).map(|c| encode(c, version))
            }
            id::SET_CUSTOM_MODE => {
                state.events.push(Event::CustomMode {
                    index: header.device,
                });
                if let Some(c) = state.controllers.get_mut(index) {
                    let direct = c.modes.iter().position(|m| m.name == "Direct");
                    c.active_mode = direct.unwrap_or(0) as i32;
                }
                None
            }
            id::UPDATE_LEDS => {
                assert_eq!(int(0) as usize, data.len());
                let colors: Vec<_> = data[6..].chunks(4).map(|c| [c[0], c[1], c[2]]).collect();
                assert_eq!(
                    usize::from(data[4]) | usize::from(data[5]) << 8,
                    colors.len()
                );
                if let Some(c) = state.controllers.get_mut(index) {
                    c.colors.clone_from(&colors);
                }
                state.events.push(Event::Colors {
                    index: header.device,
                    colors,
                });
                None
            }
            id::UPDATE_MODE => {
                assert_eq!(int(0) as usize, data.len());
                let mode = int(4) as i32;
                let end = 10 + usize::from(data[8]) - 1;
                if let Some(c) = state.controllers.get_mut(index) {
                    c.active_mode = mode;
                }
                state.events.push(Event::Mode {
                    index: header.device,
                    mode,
                    name: String::from_utf8_lossy(&data[10..end]).into(),
                });
                None
            }
            _ => None,
        };
        drop(state);
        if let Some(reply) = reply {
            stream.write_all(&wire::packet(header.device, header.packet, &reply))?;
        }
    }
}

fn encode(c: &Controller, version: u32) -> Vec<u8> {
    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend(((s.len() + 1) as u16).to_le_bytes());
        out.extend(s.as_bytes());
        out.push(0);
    }
    fn words(out: &mut Vec<u8>, words: &[u32]) {
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    }
    let count = |n: usize| (n as u16).to_le_bytes();
    let mut b = Vec::new();
    words(&mut b, &[c.kind as u32]);
    text(&mut b, &c.name);
    if version >= 1 {
        text(&mut b, &c.vendor);
    }
    for s in ["Simulated", &c.version, &c.serial, &c.location] {
        text(&mut b, s);
    }
    b.extend(count(c.modes.len()));
    words(&mut b, &[c.active_mode as u32]);
    for m in &c.modes {
        text(&mut b, &m.name);
        words(&mut b, &[0, m.flags]);
        words(&mut b, &vec![0; if version >= 3 { 9 } else { 6 }]);
        words(&mut b, &[m.color_mode]);
        b.extend(count(0));
    }
    b.extend(count(c.zones.len()));
    for z in &c.zones {
        text(&mut b, &z.name);
        words(&mut b, &[1, z.leds, z.leds, z.leds]);
        match &z.matrix {
            Some(m) => {
                b.extend(count(m.cells.len() * 4 + 8));
                words(&mut b, &[m.height, m.width]);
                words(&mut b, &m.cells);
            }
            None => b.extend(count(0)),
        }
        if version >= 4 {
            b.extend(count(0));
        }
        if version >= 5 {
            words(&mut b, &[0]);
        }
    }
    b.extend(count(c.leds.len()));
    for led in &c.leds {
        text(&mut b, led);
        words(&mut b, &[0]);
    }
    b.extend(count(c.colors.len()));
    for [r, g, bl] in &c.colors {
        b.extend([*r, *g, *bl, 0]);
    }
    if version >= 5 {
        b.extend(count(0));
        words(&mut b, &[0]);
    }
    let mut out = ((b.len() + 4) as u32).to_le_bytes().to_vec();
    out.extend(b);
    out
}
