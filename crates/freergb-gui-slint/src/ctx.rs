//! Connects the window to the daemon. Two background threads own all blocking
//! calls: the ordered command queue and the state poller from
//! `freergb-session`. Everything else runs on the UI thread.

use crate::i18n::t;
use crate::ui::{AppWindow, Shell};
use freergb_session::{poller, queue};
use serde_json::Value;
use slint::{ComponentHandle, Weak};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Done = Box<dyn FnOnce(&Ctx, queue::Reply)>;
type SliceHandler = Box<dyn Fn(&Ctx, &str, &Value)>;

struct Inner {
    ui: Weak<AppWindow>,
    jobs: Sender<queue::Job>,
    wake: Sender<()>,
    shared: Arc<Mutex<poller::Shared>>,
    slices: RefCell<BTreeMap<String, Value>>,
    pending: RefCell<Vec<(Receiver<queue::Reply>, Done)>>,
    handlers: RefCell<Vec<SliceHandler>>,
    toast: slint::Timer,
    timers: RefCell<Vec<slint::Timer>>,
    page: Cell<i32>,
}

#[derive(Clone)]
pub struct Ctx(Rc<Inner>);

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

/// Runs `f` on the UI thread with the context, if the window still exists.
pub fn on_ui(f: impl FnOnce(&Ctx) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ctx) = CTX.with_borrow(Clone::clone) {
            f(&ctx);
        }
    });
}

/// Optional state slices each page needs (see `poller::OPTIONAL`).
fn wanted(page: i32) -> &'static [&'static str] {
    match page {
        0 => &["custom_effects", "marketplace"],
        1 => &[
            "layouts",
            "layout_history",
            "mainboard_rgb",
            "keyboard_reactive",
            "network",
        ],
        2 => &["profiles", "automation", "cooling_profiles"],
        3 => &[
            "providers",
            "cooling_channels",
            "cooling_session",
            "cooling_bindings",
            "cooling_background",
            "cooling_support",
            "cooling_profiles",
            "curves",
            "sensor_values",
            "sensor_graph",
            "sensor_sources",
            "monitoring_sensors",
            "cooling_status",
            "curve_set",
            "curve_set_values",
            "hwmon",
        ],
        4 => &["monitoring_sensors", "providers", "sensor_values"],
        5 => &[
            "macros",
            "macro_status",
            "macro_device_keys",
            "automation",
            "cooling_profiles",
        ],
        6 => &["marketplace"],
        7 => &["plugins", "openrgb", "openrgb_server"],
        _ => &[],
    }
}

static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the window is minimized or closed to the tray.
pub fn hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

impl Ctx {
    pub fn new(ui: &AppWindow) -> Self {
        let (jobs, job_rx) = queue::channel();
        let (wake, wake_rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(poller::Shared::default()));
        let ctx = Self(Rc::new(Inner {
            ui: ui.as_weak(),
            jobs,
            wake: wake.clone(),
            shared: shared.clone(),
            slices: RefCell::default(),
            pending: RefCell::default(),
            handlers: RefCell::default(),
            toast: slint::Timer::default(),
            timers: RefCell::default(),
            page: Cell::new(0),
        }));
        CTX.set(Some(ctx.clone()));
        crate::live::start(wake.clone());
        std::thread::Builder::new()
            .name("api-queue".into())
            .spawn(move || {
                queue::run(
                    job_rx,
                    |method, params| Ok(freergb_client::call(method, params)?),
                    || {
                        let _ = wake.send(());
                        on_ui(Ctx::finish_jobs);
                    },
                );
            })
            .expect("spawn queue thread");
        std::thread::Builder::new()
            .name("api-poller".into())
            .spawn(move || {
                poller::run(
                    shared,
                    wake_rx,
                    poller::Deps {
                        call: |method: &str| freergb_client::call(method, Value::Null),
                        emit: |slice: &str, value: &Value| {
                            let (slice, value) = (slice.to_owned(), value.clone());
                            on_ui(move |ctx| ctx.receive(slice, value));
                        },
                        hidden: || HIDDEN.load(Ordering::Relaxed),
                    },
                );
            })
            .expect("spawn poller thread");
        ctx
    }

    pub fn ui(&self) -> AppWindow {
        // Callbacks only run while the window is alive.
        self.0.ui.upgrade().expect("window is alive")
    }

    /// Registers a page's state handler; it is called for every changed slice.
    pub fn on_slice(&self, handler: impl Fn(&Ctx, &str, &Value) + 'static) {
        self.0.handlers.borrow_mut().push(Box::new(handler));
    }

    /// Latest value of a slice, `Null` when unknown.
    pub fn slice(&self, name: &str) -> Value {
        self.0
            .slices
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn page(&self) -> i32 {
        self.0.page.get()
    }

    pub fn set_page(&self, page: i32) {
        self.0.page.set(page);
        self.0
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .wanted = wanted(page).iter().map(|s| (*s).to_owned()).collect();
        let _ = self.0.wake.send(());
    }

    /// Reads the state now instead of at the next interval.
    pub fn wake(&self) {
        let _ = self.0.wake.send(());
    }

    /// Runs `f` on the UI thread again and again while the window is visible.
    pub fn every(&self, interval: Duration, f: impl Fn(&Ctx) + 'static) {
        let ctx = self.clone();
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, interval, move || {
            if !hidden() {
                f(&ctx);
            }
        });
        self.0.timers.borrow_mut().push(timer);
    }

    pub fn set_hidden(&self, hidden: bool) {
        if HIDDEN.swap(hidden, Ordering::Relaxed) && !hidden {
            let _ = self.0.wake.send(());
        }
    }

    /// Queues a daemon call; `done` runs on the UI thread with the reply.
    pub fn call(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(&Ctx, queue::Reply) + 'static,
    ) {
        debug_assert!(queue::ALLOWED.contains(&method), "{method} is not allowed");
        let (reply, rx) = mpsc::channel();
        self.0.pending.borrow_mut().push((rx, Box::new(done)));
        let _ = self.0.jobs.send(queue::Job {
            method: method.to_owned(),
            params,
            reply,
        });
    }

    /// Queues a last call; its answer tells that all calls before it have
    /// reached the daemon.
    pub fn last_call(&self) -> Receiver<queue::Reply> {
        let (reply, done) = mpsc::channel();
        let _ = self.0.jobs.send(queue::Job {
            method: "daemon.version".into(),
            params: Value::Null,
            reply,
        });
        done
    }

    /// [`Ctx::call`] that reports failures, and `success` if it is not empty.
    pub fn act(&self, method: &str, params: Value, success: impl Into<String>) {
        let success = success.into();
        self.call(method, params, move |ctx, reply| match reply {
            Ok(_) if !success.is_empty() => ctx.toast(&success),
            Ok(_) | Err(queue::CallError::Superseded) => {}
            Err(error) => ctx.fail(&error),
        });
    }

    pub fn toast(&self, text: &str) {
        self.show_toast(text, false);
    }

    pub fn fail(&self, error: &queue::CallError) {
        self.show_toast(&error_text(error), true);
    }

    pub fn toast_error(&self, text: &str) {
        self.show_toast(text, true);
    }

    fn show_toast(&self, text: &str, bad: bool) {
        let ui = self.ui();
        let shell = ui.global::<Shell>();
        shell.set_toast(text.into());
        shell.set_toast_bad(bad);
        let weak = ui.as_weak();
        self.0.toast.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(if bad { 7 } else { 3 }),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<Shell>().set_toast("".into());
                }
            },
        );
    }

    /// Re-sends every known slice to the pages, e.g. after a language change.
    pub fn refresh(&self) {
        let slices = self.0.slices.borrow().clone();
        for (slice, value) in &slices {
            self.dispatch(slice, value);
        }
    }

    fn receive(&self, slice: String, value: Value) {
        self.0
            .slices
            .borrow_mut()
            .insert(slice.clone(), value.clone());
        self.dispatch(&slice, &value);
    }

    fn dispatch(&self, slice: &str, value: &Value) {
        for handler in self.0.handlers.borrow().iter() {
            handler(self, slice, value);
        }
    }

    fn finish_jobs(&self) {
        let mut ready = Vec::new();
        self.0.pending.borrow_mut().retain_mut(|(rx, done)| {
            let reply = match rx.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            };
            ready.push((std::mem::replace(done, Box::new(|_, _| {})), reply));
            false
        });
        for (done, reply) in ready {
            done(self, reply);
        }
    }
}

pub fn error_text(error: &queue::CallError) -> String {
    match error {
        queue::CallError::Rpc { message, .. } => message.clone(),
        queue::CallError::Transport { .. } => t("shell.offline.title"),
        queue::CallError::Forbidden { method } => method.clone(),
        queue::CallError::Superseded => String::new(),
    }
}
