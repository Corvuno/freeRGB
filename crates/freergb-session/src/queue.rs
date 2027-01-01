//! Serialized daemon command queue. Every frontend request runs on one worker
//! thread in arrival order, so a burst of slider writes can never reach the
//! daemon out of order. Setter bursts are coalesced like the Classic GUI does.

use serde::Serialize;
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender};

/// Methods the frontend may call. Mirrors `docs/LOCAL_API.md`; daemon shutdown
/// is deliberately absent: closing or using the GUI never stops the service.
pub const ALLOWED: &[&str] = &[
    "backup.status",
    "backup.export",
    "backup.inspect",
    "backup.import",
    "backup.undo",
    "community.submit",
    "community.inbox",
    "community.thread",
    "community.reply",
    "cooling.mainboard.enable",
    "marketplace.status",
    "marketplace.ratings.refresh",
    "marketplace.rate",
    "marketplace.community.set",
    "marketplace.report.prepare",
    "marketplace.refresh",
    "marketplace.install",
    "marketplace.cancel",
    "marketplace.uninstall",
    "marketplace.enable",
    "marketplace.disable",
    "daemon.version",
    "monitoring.sensors.list",
    "mainboard_rgb.get",
    "mainboard_rgb.save",
    "mainboard_rgb.test",
    "mainboard_rgb.light",
    "mainboard_rgb.place",
    "mainboard_rgb.balance",
    "network.set",
    "cooling.providers.list",
    "cooling.channels.list",
    "cooling.bindings.get",
    "cooling.bindings.save",
    "cooling.calibration.preview",
    "cooling.sessions.status",
    "cooling.sessions.start",
    "cooling.sessions.stop",
    "cooling.sessions.list",
    "cooling.sessions.stop_channel",
    "cooling.sessions.stop_all",
    "cooling.background.get",
    "cooling.background.apply",
    "cooling.support.get",
    "cooling.support.settings",
    "cooling.channels.unlock",
    "cooling.channels.confirm_pump",
    "cooling.channels.revoke",
    "cooling.profiles.list",
    "cooling.profiles.save",
    "cooling.profiles.delete",
    "cooling.profiles.activate",
    "keyboard.reactive.get",
    "keyboard.reactive.configure",
    "keyboard.reactive.disable",
    "keyboard.reactive.preview",
    "devices.list",
    "devices.set_region",
    "devices.set_brightness",
    "devices.set_gamma",
    "devices.set_balance",
    "colors.match",
    "devices.set_orientation",
    "devices.split",
    "devices.place_block",
    "devices.layout",
    "cooling.fancontrol.preview",
    "cooling.fancontrol.import",
    "device_effects.list",
    "device_effects.zones",
    "device_effects.set",
    "device_effects.clear",
    "startup.allow_hardware",
    "screen.monitors",
    "screen.get",
    "screen.set",
    "openrgb.get",
    "openrgb.set",
    "openrgb.server.get",
    "openrgb.server.set",
    "layouts.list",
    "layouts.save",
    "layouts.load",
    "layouts.history",
    "layouts.remember",
    "layouts.undo",
    "layouts.delete",
    "layouts.export",
    "layouts.import",
    "diagnostics.get",
    "diagnostics.export",
    "diagnostics.bug_report",
    "effects.list",
    "effects.default",
    "effects.get",
    "effects.set",
    "color.set",
    "brightness.set",
    "lighting.status",
    "lighting.pause",
    "cooling.fans.pause",
    "custom_effects.list",
    "custom_effects.get",
    "custom_effects.save",
    "custom_effects.delete",
    "automation.get",
    "automation.programs",
    "automation.app_rules.save",
    "automation.app_rules.enable",
    "automation.hotkeys.save",
    "automation.hotkeys.enable",
    "profiles.list",
    "profiles.save",
    "profiles.load",
    "profiles.delete",
    "plugins.list",
    "modules.status",
    "onboarding.get",
    "onboarding.complete",
    "onboarding.reset",
    "safety.acknowledge",
    "safety.revoke",
    "modules.catalog.refresh",
    "modules.setup.start",
    "modules.setup.retry",
    "modules.setup.cancel",
    "modules.setup.dismiss",
    "modules.setup.complete",
    "modules.forget",
    "modules.rollback",
    "modules.light_test",
    "plugins.start",
    "plugins.stop",
    "cooling.status",
    "cooling.curves.list",
    "cooling.curves.save",
    "cooling.curves.delete",
    "cooling.preview",
    "cooling.sensors.get",
    "cooling.sensors.save",
    "cooling.sensors.sources",
    "cooling.sensors.values",
    "cooling.sensors.catalog",
    "cooling.file_sensors.get",
    "cooling.file_sensors.save",
    "cooling.gpu.list",
    "cooling.gpu.set",
    "cooling.gpu.release",
    "cooling.curve_set.get",
    "cooling.curve_set.save",
    "cooling.curve_set.values",
    "cooling.hwmon.get",
    "cooling.hwmon.set",
    "cooling.hwmon.release",
    "cooling.hwmon.identify",
    "macros.device_keys.get",
    "macros.device_keys.save",
    "macros.device_keys.enable",
    "macros.record.start",
    "macros.record.stop",
    "macros.record.status",
    "macros.record.event",
    "macros.list",
    "macros.save",
    "macros.delete",
    "macros.run",
    "macros.cancel",
    "macros.status",
    "macros.input.enable",
];

/// High-frequency writes (slider drags) whose older queued values are obsolete.
/// Keep in sync with `is_setter` in `crates/freergb-gui/src/main.rs`.
fn is_setter(method: &str) -> bool {
    matches!(
        method,
        "brightness.set"
            | "color.set"
            | "effects.set"
            | "devices.set_region"
            | "devices.set_brightness"
            | "devices.set_gamma"
            | "device_effects.set"
            | "mainboard_rgb.balance"
            | "colors.match"
    )
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallError {
    /// Method not in [`ALLOWED`].
    Forbidden { method: String },
    /// The daemon answered with a JSON-RPC error.
    Rpc { code: i64, message: String },
    /// The daemon could not be reached or the reply was invalid.
    Transport { message: String },
    /// A newer value for the same setter replaced this one before it was sent.
    Superseded,
}

impl From<freergb_client::ClientError> for CallError {
    fn from(error: freergb_client::ClientError) -> Self {
        match error {
            freergb_client::ClientError::Rpc { code, message } => Self::Rpc { code, message },
            other => Self::Transport {
                message: other.to_string(),
            },
        }
    }
}

pub type Reply = Result<Value, CallError>;

pub struct Job {
    pub method: String,
    pub params: Value,
    pub reply: Sender<Reply>,
}

/// Whether two values of the same setter are for the same device and zone. A
/// job that defines the LEDs of a zone is only replaced by one that does too.
fn same_target(a: &Value, b: &Value) -> bool {
    ["id", "zone", "leds", "key", "header"]
        .iter()
        .all(|key| a.get(key) == b.get(key))
}

/// Adds `job` to `pending`; an older queued setter for the same method and
/// target after the last non-setter barrier is answered as superseded.
fn push_job(pending: &mut Vec<Job>, job: Job) {
    if is_setter(&job.method) {
        let start = pending
            .iter()
            .rposition(|p| !is_setter(&p.method))
            .map_or(0, |index| index + 1);
        let mut index = start;
        while index < pending.len() {
            if pending[index].method == job.method
                && same_target(&pending[index].params, &job.params)
            {
                let old = pending.remove(index);
                let _ = old.reply.send(Err(CallError::Superseded));
            } else {
                index += 1;
            }
        }
    }
    pending.push(job);
}

/// Runs queued jobs until every sender is dropped. `after_batch` runs once per
/// drained batch (used to wake the state poller).
pub fn run(
    rx: Receiver<Job>,
    mut call: impl FnMut(&str, Value) -> Reply,
    mut after_batch: impl FnMut(),
) {
    while let Ok(job) = rx.recv() {
        let mut pending = vec![job];
        while let Ok(next) = rx.try_recv() {
            push_job(&mut pending, next);
        }
        for job in pending {
            let _ = job.reply.send(call(&job.method, job.params));
        }
        after_batch();
    }
}

pub fn channel() -> (Sender<Job>, Receiver<Job>) {
    mpsc::channel()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(method: &str, params: Value) -> (Job, Receiver<Reply>) {
        let (reply, rx) = mpsc::channel();
        (
            Job {
                method: method.into(),
                params,
                reply,
            },
            rx,
        )
    }

    #[test]
    fn setter_bursts_merge_per_device_after_the_last_barrier() {
        let mut pending = Vec::new();
        let (a, a_rx) = job("devices.set_brightness", json!({"id": "a", "value": 0.1}));
        let (b, _) = job("devices.set_brightness", json!({"id": "b", "value": 0.2}));
        let (barrier, _) = job("profiles.save", json!({"name": "x"}));
        let (a2, _) = job("devices.set_brightness", json!({"id": "a", "value": 0.3}));
        let (a3, _) = job("devices.set_brightness", json!({"id": "a", "value": 0.4}));
        for j in [a, b, barrier, a2, a3] {
            push_job(&mut pending, j);
        }
        let values: Vec<_> = pending.iter().map(|j| j.params["value"].clone()).collect();
        assert_eq!(values, [json!(0.1), json!(0.2), Value::Null, json!(0.4)]);
        // The value before the barrier is kept; it was not superseded.
        assert!(a_rx.try_recv().is_err());
    }

    #[test]
    fn device_effect_bursts_merge_per_zone() {
        let (define, _) = job(
            "device_effects.set",
            json!({"id":"a","zone":"z","leds":[1]}),
        );
        let (slide, slide_rx) = job("device_effects.set", json!({"id":"a","zone":"z"}));
        let (other, _) = job("device_effects.set", json!({"id":"a","zone":"y"}));
        let (slide2, _) = job("device_effects.set", json!({"id":"a","zone":"z"}));
        let mut pending = Vec::new();
        for j in [define, slide, other, slide2] {
            push_job(&mut pending, j);
        }
        assert_eq!(
            pending.len(),
            3,
            "zones are separate, their LEDs stay defined"
        );
        assert_eq!(slide_rx.recv().unwrap(), Err(CallError::Superseded));
    }

    #[test]
    fn superseded_jobs_are_answered_and_actions_never_merge() {
        let mut pending = Vec::new();
        let (first, first_rx) = job("brightness.set", json!({"value": 0.1}));
        let (second, _) = job("brightness.set", json!({"value": 0.9}));
        let (run1, _) = job("macros.run", json!({"name": "m"}));
        let (run2, _) = job("macros.run", json!({"name": "m"}));
        for j in [first, second, run1, run2] {
            push_job(&mut pending, j);
        }
        assert_eq!(first_rx.try_recv(), Ok(Err(CallError::Superseded)));
        let methods: Vec<_> = pending.iter().map(|j| j.method.as_str()).collect();
        assert_eq!(methods, ["brightness.set", "macros.run", "macros.run"]);
    }

    #[test]
    fn headers_and_keyboard_preview_are_public_ordered_actions() {
        let mut pending = Vec::new();
        for method in [
            "mainboard_rgb.get",
            "mainboard_rgb.save",
            "mainboard_rgb.test",
            "mainboard_rgb.light",
            "mainboard_rgb.place",
            "keyboard.reactive.preview",
        ] {
            assert!(ALLOWED.contains(&method));
            let (request, _) = job(method, Value::Null);
            push_job(&mut pending, request);
        }
        assert_eq!(
            pending
                .iter()
                .map(|j| j.method.as_str())
                .collect::<Vec<_>>(),
            [
                "mainboard_rgb.get",
                "mainboard_rgb.save",
                "mainboard_rgb.test",
                "mainboard_rgb.light",
                "mainboard_rgb.place",
                "keyboard.reactive.preview"
            ]
        );
    }

    #[test]
    fn daemon_shutdown_is_not_allowed() {
        assert!(!ALLOWED.contains(&"daemon.shutdown"));
        assert!(!ALLOWED.contains(&"daemon.shutdown_if"));
    }

    #[test]
    fn public_cooling_sessions_are_allowed_and_preserve_order() {
        let (tx, rx) = channel();
        let requests = [
            (
                "cooling.sessions.start",
                json!({"mode": "manual", "control_id": "fan-a", "duty_percent": 60}),
            ),
            (
                "cooling.sessions.start",
                json!({"mode": "curve", "control_id": "fan-b"}),
            ),
            ("cooling.sessions.status", Value::Null),
            ("cooling.sessions.list", Value::Null),
            (
                "cooling.sessions.stop_channel",
                json!({"control_id": "fan-a"}),
            ),
            ("cooling.sessions.stop", json!({"job_id": 2})),
            ("cooling.sessions.stop_all", Value::Null),
        ];
        let mut replies = Vec::new();
        for (method, params) in &requests {
            assert!(ALLOWED.contains(method), "{method} must be public");
            let (request, reply) = job(method, params.clone());
            tx.send(request).unwrap();
            replies.push(reply);
        }
        drop(tx);
        let mut calls = Vec::new();
        run(
            rx,
            |method, params| {
                calls.push((method.to_string(), params.clone()));
                Ok(params)
            },
            || {},
        );
        assert_eq!(
            calls,
            requests.map(|(method, params)| (method.to_string(), params))
        );
        for (reply, (_, params)) in replies.into_iter().zip(calls) {
            assert_eq!(reply.recv().unwrap(), Ok(params));
        }
    }
}
