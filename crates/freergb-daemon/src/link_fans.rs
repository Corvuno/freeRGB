//! Fans behind a Corsair iCUE LINK hub, for display only.
//!
//! The hub answers only in software mode, so every reading is a short software
//! window (`freergb_protocols::corsair_bragi::link_hub_fans`). The lights flicker
//! for a moment, and holding software mode instead would stop the hub's own fan
//! curves. Therefore:
//! * the hub is read once when a client starts to ask for fans (the Cooling page
//!   or the setup was opened), at most once a minute. The speeds are a snapshot;
//! * a hub that another program has in software mode is left alone, and the
//!   hardware scan hands over none while other RGB software runs;
//! * a hub that did not confirm hardware mode is asked again until it does,
//!   also when nobody is looking any more;
//! * a file marks the time in which windows are opened. If freeRGB was killed
//!   in one of them, the next start ends it.
//!
//! No speed is ever sent. See docs/COOLING_SAFETY.md.

use crate::mainboard::{Channel, ProviderSummary};
use freergb_device_api::{HidTransport, SensorReading};
use freergb_hid::{HidInterfaceInfo, HidapiTransport};
use freergb_protocols::corsair_bragi::link_hub::{ChildDevice, LinkHubProbe};
use freergb_protocols::corsair_bragi::link_hub_fans::{
    fans, reporting, short_id, HubFan, SampleError,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const PROVIDER: &str = freergb_control::channels::LINK_HUB;
/// `Channel::kind` of a speed without a control.
pub const KIND: &str = "monitor";
const HUB: (u16, u16, u16) = (0x1b1c, 0x0c3f, 0xff42);
const MARKER: &str = "link-hub-window";
/// Between two readings, also when the page is opened again and again.
const PAUSE: Duration = Duration::from_secs(60);
/// A visible page asks every second, a hidden window every five.
const INTEREST: Duration = Duration::from_secs(3);
/// Between questions to a hub in use. They change nothing.
const RETRY: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(250);

type Transport = Box<dyn HidTransport>;
type Open = Box<dyn FnMut(&HidInterfaceInfo) -> Result<Transport, String> + Send>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    Ready,
    InUse,
    Error,
}

/// What the API shows of one hub.
#[derive(Clone, Debug, Default)]
struct View {
    id: String,
    fans: Vec<HubFan>,
    at: Option<Instant>,
    state: State,
}

/// One hub on the worker thread.
struct Hub {
    info: HidInterfaceInfo,
    probe: Option<LinkHubProbe<Transport>>,
    children: Vec<ChildDevice>,
    slots: BTreeSet<usize>,
    /// It has not confirmed hardware mode yet.
    owed: bool,
    /// Failed attempts to end the window in a row.
    failures: u32,
    /// Read since the page was opened.
    done: bool,
    next: Option<Instant>,
    view: View,
}

impl Hub {
    fn new(info: HidInterfaceInfo) -> Self {
        let id = short_id(info.serial.as_deref().unwrap_or(&info.path));
        Self {
            info,
            probe: None,
            children: Vec::new(),
            slots: BTreeSet::new(),
            owed: false,
            failures: 0,
            done: false,
            next: None,
            view: View {
                id: format!("{PROVIDER}:{id}"),
                ..View::default()
            },
        }
    }

    fn probe(&mut self, open: &mut Open) -> Option<&mut LinkHubProbe<Transport>> {
        if self.probe.is_none() {
            match open(&self.info) {
                Ok(transport) => {
                    self.probe = Some(LinkHubProbe::new(transport).without_raw_log());
                }
                Err(error) => {
                    tracing::debug!(%error, "iCUE LINK hub not opened");
                    self.view.state = State::Error;
                }
            }
        }
        self.probe.as_mut()
    }

    /// Ends a window that is still open. True if there is none any more.
    fn settle(&mut self, open: &mut Open) -> bool {
        if self.owed {
            self.owed = !self.probe(open).is_some_and(LinkHubProbe::end_window);
            if self.owed {
                self.probe = None;
                tracing::warn!("iCUE LINK hub has not returned to hardware mode, trying again");
            }
        }
        !self.owed
    }

    fn read(&mut self, open: &mut Open, now: Instant) {
        let Some(probe) = self.probe(open) else {
            self.next = Some(now + RETRY);
            return;
        };
        let result = probe.sample();
        // The device stays free for others until the next page.
        self.probe = None;
        self.done = true;
        self.next = Some(now + PAUSE);
        match result {
            Ok(sample) => {
                if let Some(list) = &sample.children {
                    if *list != self.children {
                        // Slots may have other devices now.
                        self.slots.clear();
                        self.children.clone_from(list);
                    }
                }
                self.slots.extend(reporting(&sample));
                self.view.fans = fans(&sample, &self.children, &self.slots);
                self.view.at = Some(Instant::now());
                self.view.state = State::Ready;
            }
            Err(error) => {
                tracing::debug!(%error, "iCUE LINK hub not read");
                self.view.state = State::Error;
                match error {
                    SampleError::InUse => {
                        self.view.state = State::InUse;
                        self.done = false;
                        self.next = Some(now + RETRY);
                    }
                    SampleError::NotRestored => {
                        self.owed = true;
                        self.next = Some(now + Duration::from_secs(1));
                    }
                    SampleError::Probe(_) => {}
                }
            }
        }
    }
}

/// The hubs and the marker file; no threads, so that tests can step it.
struct Reader {
    hubs: Vec<Hub>,
    open: Open,
    marker: Option<PathBuf>,
    marked: bool,
    keep: bool,
}

impl Reader {
    fn new(open: Open, marker: Option<PathBuf>) -> Self {
        Self {
            hubs: Vec::new(),
            open,
            // Left behind by a freeRGB that was killed.
            marked: marker.as_ref().is_some_and(|path| path.exists()),
            marker,
            keep: false,
        }
    }

    fn devices(&mut self, list: &[HidInterfaceInfo]) {
        self.hubs
            .retain(|hub| list.iter().any(|info| info.path == hub.info.path));
        for info in list {
            if !self.hubs.iter().any(|hub| hub.info.path == info.path) {
                let mut hub = Hub::new(info.clone());
                if self.marked {
                    match hub
                        .probe(&mut self.open)
                        .map(LinkHubProbe::in_software_mode)
                    {
                        Some(Ok(software)) => hub.owed = software,
                        // Unknown: the marker stays for the next start.
                        _ => self.keep = true,
                    }
                }
                self.hubs.push(hub);
            }
        }
    }

    /// True while there is something to do.
    fn step(&mut self, wanted: bool, now: Instant) -> bool {
        let mut settled = true;
        for hub in &mut self.hubs {
            let due = hub.next.is_none_or(|at| now >= at);
            if hub.owed && due {
                if hub.settle(&mut self.open) {
                    hub.failures = 0;
                    hub.probe = None;
                    hub.next = Some(now + PAUSE);
                } else {
                    hub.failures += 1;
                    let pause = (1 << hub.failures.min(6)).min(60);
                    hub.next = Some(now + Duration::from_secs(pause));
                }
            }
            settled &= !hub.owed;
            if !wanted {
                hub.done = false;
                continue;
            }
            let due = hub.next.is_none_or(|at| now >= at);
            if hub.owed || hub.done || !due {
                continue;
            }
            if !self.marked {
                self.marked = true;
                if let Some(path) = &self.marker {
                    if let Err(error) = std::fs::write(path, b"") {
                        tracing::warn!(%error, "iCUE LINK hub marker not written");
                    }
                }
            }
            hub.read(&mut self.open, now);
            settled &= !hub.owed;
        }
        if !wanted && settled && self.marked && !self.hubs.is_empty() {
            self.marked = false;
            if let Some(path) = self.marker.as_ref().filter(|_| !self.keep) {
                let _ = std::fs::remove_file(path);
            }
        }
        wanted || !settled
    }

    fn views(&self) -> Vec<View> {
        self.hubs.iter().map(|hub| hub.view.clone()).collect()
    }
}

#[derive(Default)]
struct Inner {
    devices: Vec<HidInterfaceInfo>,
    /// A hub is there, but other RGB software may be using it.
    taken: bool,
    changed: bool,
    /// The last two requests; only repeated ones count as interest.
    asked: [Option<Instant>; 2],
    views: Vec<View>,
    stop: bool,
}

impl Inner {
    fn wanted(&self, now: Instant) -> bool {
        let recent = |at: Instant, then: Instant| at.saturating_duration_since(then) <= INTEREST;
        match self.asked {
            [Some(before), Some(last)] => recent(now, last) && recent(last, before),
            // A single question gets one answer as well.
            [None, Some(last)] => recent(now, last),
            _ => false,
        }
    }
}

type Shared = Arc<(Mutex<Inner>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.0.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct LinkFans {
    shared: Shared,
    marker: Option<PathBuf>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl LinkFans {
    /// Where to note open windows; without it nothing is noted.
    pub fn set_state_dir(&mut self, dir: Option<PathBuf>) {
        self.marker = dir.map(|dir| dir.join(MARKER));
    }

    /// Hardware scan hook while freeRGB leaves the hardware alone, because of
    /// `others` or because the user paused it.
    pub fn release(&mut self, list: &[HidInterfaceInfo], others: bool) {
        let present = list.iter().any(is_hub);
        self.scan(&[], &|_| true);
        lock(&self.shared).taken = present && others;
    }

    /// Hardware scan hook: the hubs that nobody else drives.
    pub fn scan(&mut self, list: &[HidInterfaceInfo], claimed: &dyn Fn(&HidInterfaceInfo) -> bool) {
        let found: Vec<_> = list
            .iter()
            .filter(|i| is_hub(i) && !claimed(i))
            .cloned()
            .collect();
        {
            let mut inner = lock(&self.shared);
            inner.taken = false;
            if inner.devices == found {
                return;
            }
            inner.devices = found;
            inner.changed = true;
        }
        if self.worker.is_none() {
            let open: Open = Box::new(|info| {
                HidapiTransport::open(info)
                    .map(|t| Box::new(t) as Transport)
                    .map_err(|e| e.to_string())
            });
            let reader = Reader::new(open, self.marker.clone());
            let shared = self.shared.clone();
            self.worker = std::thread::Builder::new()
                .name("link-fans".into())
                .spawn(move || work(&shared, reader))
                .ok();
        }
        self.shared.1.notify_one();
    }

    /// Someone wants to see the fans.
    pub fn ask(&self) {
        let mut inner = lock(&self.shared);
        inner.asked = [inner.asked[1], Some(Instant::now())];
        drop(inner);
        self.shared.1.notify_one();
    }

    pub fn channels(&self) -> Vec<Channel> {
        let views = &lock(&self.shared).views;
        each(views)
            .map(|(view, fan)| {
                let id = format!("{}/{}", view.id, fan.key);
                Channel {
                    provider: PROVIDER,
                    id: id.clone(),
                    device_id: view.id.clone(),
                    name: fan.name.clone(),
                    kind: KIND.into(),
                    reading: reading(view, fan, &id),
                    control_available: false,
                    writable: false,
                    physical_mapping: "reported_by_device",
                    electrical_mode: "unknown",
                    sensor_id: id,
                    hardware_name: NAME.into(),
                    support: None,
                }
            })
            .collect()
    }

    /// `None` without a hub.
    pub fn summary(&self) -> Option<ProviderSummary> {
        let inner = lock(&self.shared);
        if inner.devices.is_empty() && !inner.taken {
            return None;
        }
        let any = |state| inner.views.iter().any(|view| view.state == state);
        let (status, reason, message) = if inner.taken || any(State::InUse) {
            ("busy", "in_use", "Another program controls the hub.")
        } else if any(State::Error) {
            ("faulted", "error", "The hub does not answer.")
        } else if any(State::Ready) {
            (
                "ready",
                "",
                "Speeds as of the last reading; the hub controls its fans.",
            )
        } else {
            ("starting", "waiting", "The hub has not been read yet.")
        };
        Some(ProviderSummary {
            id: PROVIDER,
            name: NAME,
            status: status.into(),
            message: message.into(),
            reason,
            read_only: true,
            control_enabled: false,
            rgb_supported: false,
            age_ms: inner.views.iter().filter_map(|v| v.at).map(age).min(),
            board: None,
        })
    }

    /// Returns once every hub runs by itself again, or does not answer.
    pub fn shutdown(&mut self) {
        lock(&self.shared).stop = true;
        self.shared.1.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for LinkFans {
    fn drop(&mut self) {
        self.shutdown();
    }
}

const NAME: &str = "Corsair iCUE LINK Hub";

fn is_hub(info: &HidInterfaceInfo) -> bool {
    (info.vid, info.pid, info.usage_page) == HUB
}

fn age(at: Instant) -> u64 {
    at.elapsed().as_millis() as u64
}

fn each(views: &[View]) -> impl Iterator<Item = (&View, &HubFan)> {
    views
        .iter()
        .flat_map(|view| view.fans.iter().map(move |fan| (view, fan)))
}

fn reading(view: &View, fan: &HubFan, id: &str) -> SensorReading {
    SensorReading {
        id: id.to_owned(),
        name: fan.name.clone(),
        unit: "RPM".into(),
        value: fan
            .rpm
            .map(f64::from)
            .filter(|_| view.state == State::Ready),
        age_ms: view.at.map_or(u64::MAX, age),
    }
}

fn work(shared: &Shared, mut reader: Reader) {
    let mut active = false;
    loop {
        let (changed, wanted, stop) = {
            let mut inner = lock(shared);
            // Sleeps for good while nobody asks and nothing is owed.
            while !inner.stop && !inner.changed && !active && !inner.wanted(Instant::now()) {
                inner = shared.1.wait(inner).unwrap_or_else(|e| e.into_inner());
            }
            let changed = std::mem::take(&mut inner.changed).then(|| inner.devices.clone());
            (changed, inner.wanted(Instant::now()), inner.stop)
        };
        if let Some(list) = changed {
            reader.devices(&list);
        }
        active = reader.step(wanted && !stop, Instant::now());
        if stop {
            // One more attempt; the marker file stays for the next start.
            for hub in &mut reader.hubs {
                hub.settle(&mut reader.open);
            }
            reader.step(false, Instant::now());
            return;
        }
        let mut inner = lock(shared);
        inner.views = reader.views();
        if active {
            // Another question must not shorten the pause.
            let until = Instant::now() + TICK;
            while !inner.stop && !inner.changed {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let woken = shared.1.wait_timeout(inner, left);
                inner = woken.unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freergb_device_api::mock::MockTransport;

    #[derive(Default)]
    struct Sim {
        mode: u8,
        windows: u32,
        reports: u32,
        /// Refuses this many returns to hardware mode.
        stuck: u32,
    }

    fn info(path: &str) -> HidInterfaceInfo {
        HidInterfaceInfo {
            vid: HUB.0,
            pid: HUB.1,
            interface: 0,
            usage_page: HUB.2,
            usage: 1,
            manufacturer: None,
            product: None,
            serial: Some("SECRET1".into()),
            path: path.into(),
        }
    }

    /// A hub with an RX fan in slot 0 and an AIO in slot 1.
    fn answer(sim: &mut Sim, open: &mut u8, r: &[u8]) -> Vec<Vec<u8>> {
        sim.reports += 1;
        let cmd = r[3];
        let mut out = vec![0, 0, cmd, 0];
        match cmd {
            0x12 | 0x05 => {}
            0x02 => out.push(sim.mode),
            0x01 => {
                assert_eq!(r[4], 3, "only the mode may be written");
                if r[6] == 1 && sim.stuck > 0 {
                    sim.stuck -= 1;
                    out[3] = 3;
                } else {
                    sim.mode = r[6];
                    sim.windows += u32::from(r[6] == 2);
                }
            }
            0x09 => out[3] = 3,
            0x0d if sim.mode == 2 => *open = r[5],
            0x08 if *open == 0x36 => {
                out.extend([0x21, 0, 2]);
                for (kind, id) in [(15, b"FAN-SERIAL"), (17, b"AIO-SERIAL")] {
                    out.extend([0, 0, kind, 0, 0, 0, 5, 10]);
                    out.extend(id);
                }
            }
            0x08 => out.extend([0x25, 0, 3, 1, 0, 0, 0, 0xd8, 2, 0, 0xa2, 6]),
            _ => panic!("unexpected command {cmd:#x}"),
        }
        out.resize(512, 0);
        vec![out]
    }

    struct Rig {
        sim: Arc<Mutex<Sim>>,
        reader: Reader,
        t: Instant,
    }

    impl Rig {
        fn new(marker: Option<PathBuf>, mode: u8, stuck: u32) -> Self {
            let sim = Arc::new(Mutex::new(Sim {
                mode,
                stuck,
                ..Sim::default()
            }));
            let hub = sim.clone();
            let open: Open = Box::new(move |_| {
                let (hub, mut open) = (hub.clone(), 0);
                Ok(Box::new(MockTransport::new(513, 513, move |r| {
                    answer(&mut hub.lock().unwrap(), &mut open, r)
                })))
            });
            let mut reader = Reader::new(open, marker);
            reader.devices(&[info("a")]);
            Self {
                sim,
                reader,
                t: Instant::now(),
            }
        }
        fn step(&mut self, wanted: bool, seconds: u64) -> bool {
            self.reader
                .step(wanted, self.t + Duration::from_secs(seconds))
        }
        fn mode(&self) -> u8 {
            self.sim.lock().unwrap().mode
        }
        fn windows(&self) -> u32 {
            self.sim.lock().unwrap().windows
        }
    }

    fn marker(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("frgb-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn the_hub_is_read_once_per_opened_page() {
        let path = marker("once");
        let mut rig = Rig::new(Some(path.clone()), 1, 0);
        assert!(!rig.step(false, 0));
        assert_eq!(rig.sim.lock().unwrap().reports, 0, "nobody looks");

        for second in 0..600 {
            rig.step(true, second);
        }
        assert_eq!((rig.windows(), rig.mode()), (1, 1));
        assert!(!rig.step(false, 600));
        assert!(!path.exists());

        rig.step(true, 610);
        rig.step(false, 620);
        rig.step(true, 630);
        assert_eq!(rig.windows(), 2, "opened again within a minute");
        rig.step(true, 671);
        assert_eq!(rig.windows(), 3);
    }

    #[test]
    fn fans_appear_as_speeds_that_nobody_can_set() {
        let mut rig = Rig::new(None, 1, 0);
        rig.step(true, 0);
        let link = LinkFans::default();
        assert!(link.summary().is_none());
        {
            let mut inner = lock(&link.shared);
            inner.views = rig.reader.views();
            inner.devices = vec![info("a")];
        }
        let channels = link.channels();
        let seen: Vec<_> = channels
            .iter()
            .map(|c| (c.name.as_str(), c.reading.value))
            .collect();
        assert_eq!(seen, [("RX fan", Some(728.0)), ("AIO pump", Some(1698.0))]);
        assert!(channels.iter().all(|c| !c.writable && !c.control_available));
        let all = serde_json::to_string(&channels).unwrap();
        assert!(!all.contains("SECRET") && !all.contains("SERIAL"));
        assert_eq!(link.summary().unwrap().status, "ready");

        // The user can name them.
        let bindings = serde_json::from_value(serde_json::json!({"version": 1, "bindings": [
            {"provider": PROVIDER, "device_id": channels[0].device_id,
             "control_id": channels[0].id, "tachometer_id": null,
             "header": "Vorne", "role": "fan"}]}))
        .unwrap();
        let mut saved = crate::channel_bindings::Bindings::default();
        assert!(saved.save(bindings, &channels).is_ok());
    }

    #[test]
    fn a_hub_in_use_is_not_switched_and_is_read_once_it_is_free() {
        let mut rig = Rig::new(None, 2, 0);
        rig.step(true, 0);
        assert_eq!((rig.windows(), rig.mode()), (0, 2));
        assert_eq!(rig.reader.views()[0].state, State::InUse);
        rig.sim.lock().unwrap().mode = 1;
        rig.step(true, 11);
        assert_eq!(rig.reader.views()[0].fans.len(), 2);
    }

    #[test]
    fn other_software_is_named_as_the_reason_for_missing_fans() {
        let mut link = LinkFans::default();
        link.release(&[], true);
        assert!(link.summary().is_none(), "no hub");
        link.release(&[info("a")], false);
        assert!(link.summary().is_none(), "paused by the user");
        link.release(&[info("a")], true);
        assert_eq!(link.summary().unwrap().reason, "in_use");
        assert!(link.worker.is_none(), "nothing is opened");
    }

    #[test]
    fn an_open_window_is_ended_even_when_nobody_looks() {
        let path = marker("owed");
        let mut rig = Rig::new(Some(path.clone()), 1, 4);
        assert!(rig.step(true, 0));
        assert_eq!(rig.mode(), 2);
        assert!(rig.step(false, 0), "still something to do");
        assert!(path.exists());
        assert!(!rig.step(false, 1));
        assert_eq!(rig.mode(), 1);
        assert!(!path.exists());
    }

    #[test]
    fn a_window_left_by_a_killed_process_is_ended_at_the_next_start() {
        let path = marker("killed");
        std::fs::write(&path, b"").unwrap();
        let mut rig = Rig::new(Some(path.clone()), 2, 0);
        assert!(!rig.step(false, 0));
        assert_eq!(rig.mode(), 1);
        assert!(!path.exists());
    }

    #[test]
    fn only_repeated_questions_count_as_interest() {
        let t = Instant::now();
        let at = |s: u64| Some(t + Duration::from_secs(s));
        let wanted = |asked, now: u64| {
            let inner = Inner {
                asked,
                ..Inner::default()
            };
            inner.wanted(t + Duration::from_secs(now))
        };
        assert!(!wanted([None, None], 0));
        assert!(wanted([None, at(0)], 1), "a first look");
        assert!(wanted([at(9), at(10)], 11));
        assert!(!wanted([at(5), at(10)], 10), "a window in the background");
        assert!(!wanted([at(9), at(10)], 20));
    }
}
