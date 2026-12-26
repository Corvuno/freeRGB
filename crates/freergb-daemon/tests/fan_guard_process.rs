#![cfg(all(target_os = "linux", feature = "cooling-fixture"))]
//! The real daemon and its real guard process against simulated fans: a fake
//! hwmon tree and file-backed GPU fans. Proves process behaviour and timing,
//! not that a physical driver or BIOS accepts the return.
//!
//! Fans are redirected into a temporary directory and the fixture build skips
//! the device scan, so no real device is opened.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);

struct Rig {
    root: PathBuf,
    daemon: Child,
}

impl Rig {
    /// Two motherboard headers, one amdgpu fan and two GPU fans, all taken
    /// over by the daemon at a low manual duty.
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("frgb-guard-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["run", "gpu", "config", "data"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for (chip, files) in [
            (
                "hwmon0",
                &[
                    ("name", "nct6798"),
                    ("temp1_input", "45000"),
                    ("pwm1", "128"),
                    ("pwm1_enable", "5"),
                    ("pwm2", "77"),
                    ("pwm2_enable", "2"),
                ][..],
            ),
            (
                "hwmon1",
                &[
                    ("name", "amdgpu"),
                    ("temp1_input", "50000"),
                    ("pwm1", "60"),
                    ("pwm1_enable", "2"),
                ][..],
            ),
        ] {
            let dir = root.join("class").join(chip);
            std::fs::create_dir_all(&dir).unwrap();
            for (name, value) in files {
                std::fs::write(dir.join(name), format!("{value}\n")).unwrap();
            }
        }
        for fan in ["fan0", "fan1"] {
            std::fs::write(root.join("gpu").join(fan), "auto").unwrap();
        }
        let daemon = spawn_daemon(&root);
        let mut rig = Self { root, daemon };
        rig.wait_started();
        let version = rig.call("onboarding.get", json!(null))["safety_text_version"].clone();
        rig.call(
            "safety.acknowledge",
            json!({"version": version, "accepted": true}),
        );
        let chips = rig.call("cooling.hwmon.get", json!(null))["chips"].clone();
        for chip in chips.as_array().unwrap() {
            for pwm in chip["pwms"].as_array().unwrap() {
                rig.call(
                    "cooling.hwmon.set",
                    json!({"channel_id": pwm["channel_id"], "mode": "manual", "percent": 45.0}),
                );
            }
        }
        for fan in ["sim:fan0", "sim:fan1"] {
            rig.call(
                "cooling.gpu.set",
                json!({"fan_id": fan, "mode": "manual", "percent": 45.0}),
            );
        }
        rig.assert_controlled();
        rig
    }

    fn wait_started(&mut self) {
        assert!(
            wait(Duration::from_secs(30), || self
                .try_call("daemon.version", json!(null))
                .is_some()),
            "daemon did not start"
        );
    }
    /// Starts quiet mode; every call here is a client that disconnects again.
    fn start_quiet(&mut self) {
        assert!(
            wait(Duration::from_secs(10), || self
                .try_call("cooling.quiet.start", json!(null))
                .is_some_and(|r| r["result"]["active"] == true)),
            "quiet mode did not start: {}",
            self.call("cooling.quiet.get", json!(null))
        );
        assert!(
            wait(Duration::from_secs(5), || self.quiet()),
            "fans are not at the 40% floor"
        );
    }
    fn quiet(&self) -> bool {
        self.read("class/hwmon0/pwm1") == "102" && self.read("gpu/fan0") == "manual 40"
    }

    fn try_call(&mut self, method: &str, params: Value) -> Option<Value> {
        let mut stream = UnixStream::connect(self.root.join("run/freergb.sock")).ok()?;
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        writeln!(stream, "{request}").ok()?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).ok()?;
        serde_json::from_str(&line).ok()
    }
    fn call(&mut self, method: &str, params: Value) -> Value {
        let reply = self.try_call(method, params).expect(method);
        assert!(reply["error"].is_null(), "{method}: {reply}");
        reply["result"].clone()
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name))
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
    fn hwmon_returned(&self) -> bool {
        self.read("class/hwmon0/pwm1_enable") == "5"
            && self.read("class/hwmon0/pwm2_enable") == "2"
            && self.read("class/hwmon1/pwm1_enable") == "2"
    }
    fn gpu_returned(&self) -> bool {
        self.read("gpu/fan0") == "auto" && self.read("gpu/fan1") == "auto"
    }
    fn controlled(&self) -> bool {
        ["hwmon0/pwm1", "hwmon0/pwm2", "hwmon1/pwm1"]
            .iter()
            .all(|pwm| {
                self.read(&format!("class/{pwm}_enable")) == "1"
                    && self.read(&format!("class/{pwm}")) == "115"
            })
            && self.read("gpu/fan0") == "manual 45"
            && self.read("gpu/fan1") == "manual 45"
    }
    fn assert_controlled(&self) {
        assert!(
            wait(Duration::from_secs(15), || self.controlled()),
            "fans are not controlled at 45%"
        );
    }
    /// Every fan is back within the limit and stays back.
    fn assert_returned_since(&self, incident: Instant, case: &str) {
        let ok = wait(LIMIT.saturating_sub(incident.elapsed()), || {
            self.hwmon_returned() && self.gpu_returned()
        });
        let elapsed = incident.elapsed();
        assert!(
            ok,
            "{case}: not returned within 5 s: {} {} {} {} {}",
            self.read("class/hwmon0/pwm1_enable"),
            self.read("class/hwmon0/pwm2_enable"),
            self.read("class/hwmon1/pwm1_enable"),
            self.read("gpu/fan0"),
            self.read("gpu/fan1"),
        );
        println!("{case}: all fans returned after {} ms", elapsed.as_millis());
        std::thread::sleep(Duration::from_millis(700));
        assert!(
            self.hwmon_returned() && self.gpu_returned(),
            "{case}: undone"
        );
    }

    fn signal(&self, signal: &str) {
        kill(self.daemon.id(), signal);
    }
    fn guard(&self) -> Option<u32> {
        guard_of(&self.root)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.root.join("gpu/block"));
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        if let Some(guard) = self.guard() {
            wait(Duration::from_secs(12), || self.guard().is_none());
            if self.guard() == Some(guard) {
                kill(guard, "KILL");
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn spawn_daemon(root: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_freergbd"))
        .arg("--no-modules")
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("FREERGB_HWMON_ROOT", root.join("class"))
        .env("FREERGB_SIM_GPU_DIR", root.join("gpu"))
        .stdin(Stdio::null())
        .spawn()
        .unwrap()
}

fn wait(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn kill(pid: u32, signal: &str) {
    assert!(Command::new("kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .status()
        .unwrap()
        .success());
}
fn fifo(path: &Path) {
    let _ = std::fs::remove_file(path);
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}
/// The running guard process that belongs to this test's state directory.
fn guard_of(root: &Path) -> Option<u32> {
    let state = root.join("config/freergb");
    let state = state.to_str().unwrap().as_bytes();
    std::fs::read_dir("/proc").unwrap().flatten().find_map(|e| {
        let pid = e.file_name().to_str()?.parse().ok()?;
        let line = std::fs::read(e.path().join("cmdline")).ok()?;
        let mut args = line.split(|b| *b == 0);
        (args.nth(1)? == b"--fan-guard" && args.next()? == state).then_some(pid)
    })
}

#[test]
fn killed_or_aborted_daemon_returns_every_fan() {
    for signal in ["KILL", "ABRT"] {
        let rig = Rig::new(&signal.to_lowercase());
        let incident = Instant::now();
        rig.signal(signal);
        rig.assert_returned_since(incident, signal);
        assert!(
            wait(LIMIT, || rig.guard().is_none()),
            "guard must end after its work"
        );
        assert!(
            rig.root
                .join("config/freergb/hwmon-control-journal.json")
                .exists(),
            "the guard leaves the journal to the next daemon"
        );
    }
}

#[test]
fn frozen_daemon_returns_every_fan_and_resumes_afterwards() {
    let rig = Rig::new("freeze");
    let incident = Instant::now();
    rig.signal("STOP");
    rig.assert_returned_since(incident, "freeze");
    rig.signal("CONT");
    rig.assert_controlled();
    // The guard is armed again after the recovery.
    let incident = Instant::now();
    rig.signal("STOP");
    rig.assert_returned_since(incident, "second freeze");
}

#[test]
fn blocked_driver_calls_return_every_fan() {
    let rig = Rig::new("block");
    // A sensor read and a GPU write that never finish. The GPU write also
    // holds the engine lock, so the API is deadlocked as well.
    let sensor = rig.root.join("class/hwmon0/temp1_input");
    fifo(&sensor);
    std::fs::write(rig.root.join("gpu/block"), "").unwrap();
    let incident = Instant::now();
    rig.assert_returned_since(incident, "blocked drivers");
    assert!(
        rig.guard().is_some(),
        "daemon still runs, so does the guard"
    );
    // Unblock the sensor: the header loop takes its fans back.
    let healthy = rig.root.join("temp");
    std::fs::write(&healthy, "45000\n").unwrap();
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&sensor)
        .unwrap();
    std::fs::rename(&healthy, &sensor).unwrap();
    writeln!(writer, "45000").unwrap();
    drop(writer);
    assert!(
        wait(Duration::from_secs(10), || rig
            .read("class/hwmon0/pwm1_enable")
            == "1"
            && rig.read("class/hwmon0/pwm2_enable") == "1"),
        "headers not taken back"
    );
    assert!(rig.gpu_returned(), "GPU loop is still blocked");
}

#[test]
fn one_stuck_header_does_not_delay_the_others() {
    let rig = Rig::new("stuck");
    rig.signal("STOP");
    fifo(&rig.root.join("class/hwmon0/pwm1_enable"));
    let incident = Instant::now();
    rig.signal("KILL");
    assert!(wait(LIMIT, || rig.gpu_returned()
        && rig.read("class/hwmon0/pwm2_enable") == "2"
        && rig.read("class/hwmon1/pwm1_enable") == "2"));
    assert!(incident.elapsed() < LIMIT);
}

#[test]
fn lost_guard_is_replaced_and_the_new_one_works() {
    let rig = Rig::new("replace");
    // Signals sent to the whole service must not end the guard.
    let first = rig.guard().unwrap();
    for signal in ["INT", "TERM", "HUP"] {
        kill(first, signal);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.guard(), Some(first));
    let mut previous = first;
    for signal in ["KILL", "STOP"] {
        kill(previous, signal);
        assert!(
            wait(Duration::from_secs(10), || rig
                .guard()
                .is_some_and(|pid| pid != previous)),
            "no new guard after {signal}"
        );
        previous = rig.guard().unwrap();
    }
    rig.assert_controlled();
    let incident = Instant::now();
    rig.signal("KILL");
    rig.assert_returned_since(incident, "kill after guard replacement");
}

#[test]
fn orderly_stop_returns_fans_and_ends_the_guard() {
    let mut rig = Rig::new("term");
    let incident = Instant::now();
    rig.signal("TERM");
    rig.assert_returned_since(incident, "SIGTERM");
    assert!(wait(LIMIT, || rig.daemon.try_wait().unwrap().is_some()));
    assert!(rig.daemon.wait().unwrap().success());
    assert!(rig.guard().is_none());
    for journal in ["hwmon-control-journal.json", "gpu-control-journal.json"] {
        assert!(!rig.root.join("config/freergb").join(journal).exists());
    }
}

#[test]
fn quiet_mode_outlives_its_client_and_ends_with_heat_or_a_lost_sensor() {
    let mut rig = Rig::new("quiet-end");
    let sensor = rig.root.join("class/hwmon1/temp1_input");
    for (value, reason) in [("81000\n", "too_warm"), ("error\n", "sensor_lost")] {
        rig.start_quiet();
        // No client is connected for longer than any staleness limit.
        std::thread::sleep(Duration::from_secs(5));
        assert!(rig.quiet(), "stopped without a client");
        std::fs::write(&sensor, value).unwrap();
        let incident = Instant::now();
        assert!(wait(LIMIT, || rig.read("class/hwmon0/pwm1") != "102"
            && rig.read("gpu/fan0") != "manual 40"));
        println!("{reason}: normal speed after {:?}", incident.elapsed());
        let view = rig.call("cooling.quiet.get", json!(null));
        assert_eq!(view["active"], false);
        assert_eq!(view["ended"]["reason"], reason);
        std::fs::write(&sensor, "50000\n").unwrap();
        rig.assert_controlled();
    }
}

#[test]
fn daemon_killed_in_quiet_mode_returns_fans_and_restarts_with_normal_speed() {
    let mut rig = Rig::new("quiet-kill");
    rig.start_quiet();
    let incident = Instant::now();
    rig.signal("KILL");
    rig.assert_returned_since(incident, "kill in quiet mode");
    rig.daemon.wait().unwrap();
    assert!(wait(LIMIT, || rig.guard().is_none()));
    rig.daemon = spawn_daemon(&rig.root);
    rig.wait_started();
    assert_eq!(rig.call("cooling.quiet.get", json!(null))["active"], false);
    // The saved motherboard settings are back, at their own speed.
    assert!(wait(Duration::from_secs(10), || rig
        .read("class/hwmon0/pwm1")
        == "115"));
}

#[test]
fn daemon_frozen_in_quiet_mode_returns_fans_and_ends_it() {
    let mut rig = Rig::new("quiet-freeze");
    rig.start_quiet();
    let incident = Instant::now();
    rig.signal("STOP");
    rig.assert_returned_since(incident, "freeze in quiet mode");
    std::thread::sleep(Duration::from_secs(11).saturating_sub(incident.elapsed()));
    rig.signal("CONT");
    rig.assert_controlled();
    let view = rig.call("cooling.quiet.get", json!(null));
    assert_eq!(view["ended"]["reason"], "interrupted");
}
