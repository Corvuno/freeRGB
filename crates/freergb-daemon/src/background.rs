//! Background (boot-time) fan control configuration. The daemon only validates
//! and hands the saved per-channel curves to the protected service through an
//! elevated, consented helper (UAC); the service runs them without a GUI or
//! daemon and publishes a status file. See `COOLING_BROAD_SUPPORT_PLAN.md` WP4.
use crate::cooling_sessions::{SessionPolicy, StartRequest};
use crate::quiet::{can_slow, Fans};
use freergb_control::FanCurve;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_CHANNELS: usize = 8;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundChannel {
    pub control_id: String,
    pub temperature_id: String,
    pub rpm_id: String,
    pub curve: FanCurve,
    /// The user physically confirmed a normal fan and its tachometer.
    pub confirmed_fan: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundRequest {
    pub channels: Vec<BackgroundChannel>,
}

/// Tested duty/RPM pairs from the guided channel test (plausibility bands).
pub type Plausibility = Vec<(u8, f32)>;

/// One protected configuration entry; re-validated by the service.
pub fn protected_entry(
    channel: &BackgroundChannel,
    policy: &SessionPolicy,
    plausibility: Option<&Plausibility>,
) -> Result<Value, String> {
    let plan = StartRequest {
        mode: "curve".into(),
        control_id: channel.control_id.clone(),
        temperature_id: channel.temperature_id.clone(),
        rpm_id: channel.rpm_id.clone(),
        confirmed_fan: channel.confirmed_fan,
        curve: Some(channel.curve.clone()),
        critical_c: None,
        duty_percent: None,
        composite_output: None,
        composite_feed: None,
        target_rpm: None,
        rpm_duty: None,
        closed_loop: false,
        pi: None,
        linear: None,
        sweep: None,
        shaping: None,
        origin: None,
        rpm_map: None,
    }
    .plan(policy)?;
    let mut entry = json!({
        "control_id": channel.control_id,
        "temperature_id": channel.temperature_id,
        "rpm_id": channel.rpm_id,
        "role": match plan.role {
            freergb_control::channels::ChannelRole::Fan => "fan",
            freergb_control::channels::ChannelRole::Pump => "pump",
        },
        "tier": plan.tier.as_str(),
        "floor_percent": plan.minimum_percent,
        "critical_c": plan.critical_c,
        // The service only knows straight lines between at most 16 points.
        "curve": channel.curve.to_linear(16),
    });
    if plan.role == freergb_control::channels::ChannelRole::Pump && plan.minimum_percent < 100 {
        entry["pump_unlocked"] = json!(true);
    }
    if let Some(bands) = plausibility {
        entry["plausibility"] = bands
            .iter()
            .map(|(duty, rpm)| json!({"duty_percent": duty, "rpm": rpm}))
            .collect();
    }
    Ok(entry)
}

#[derive(Clone, Debug, Serialize)]
pub struct ApplyState {
    pub state: &'static str,
    pub error: Option<String>,
}

/// The service keeps quiet mode for 90 s after each request. A daemon that is
/// gone therefore gives the fans back by itself.
const QUIET_RENEWAL: Duration = Duration::from_secs(30);

#[derive(Default)]
struct QuietLease {
    asked: Option<Instant>,
    /// A helper process is asking right now.
    busy: bool,
    refused: bool,
}

pub struct Background {
    helper: Option<PathBuf>,
    path: Option<PathBuf>,
    status_path: Option<PathBuf>,
    /// What the service runs. A refused change is taken back.
    saved: Arc<Mutex<BackgroundRequest>>,
    apply: Arc<Mutex<ApplyState>>,
    quiet: Arc<Mutex<QuietLease>>,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            helper: None,
            path: None,
            status_path: None,
            saved: Arc::default(),
            apply: Arc::new(Mutex::new(ApplyState {
                state: "idle",
                error: None,
            })),
            quiet: Arc::default(),
        }
    }
}

const TIMED_OUT: &str = "UAC confirmation timed out; check the background status";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn store(path: &std::path::Path, request: &BackgroundRequest) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(request).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, path).map_err(|e| e.to_string())
}

fn bounded_read(path: &std::path::Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

impl Background {
    /// `helper` is the bundled `freergb-mainboard.exe`; the status file lives
    /// next to the protected broker under `%ProgramFiles%\freeRGB`.
    pub fn enable(mut self, helper: PathBuf) -> Self {
        self.status_path = std::env::var_os("ProgramFiles").map(|root| {
            PathBuf::from(root)
                .join("freeRGB")
                .join("mainboard-control-status.json")
        });
        self.helper = Some(helper);
        self
    }
    pub fn with_file(mut self, path: PathBuf) -> Self {
        if let Some(bytes) = bounded_read(&path, 256 * 1024) {
            if let Ok(saved) = serde_json::from_slice::<BackgroundRequest>(&bytes) {
                *lock(&self.saved) = saved;
            }
        }
        self.path = Some(path);
        self
    }
    pub fn helper(&self) -> Option<PathBuf> {
        self.helper.clone()
    }

    pub fn view(&self) -> Value {
        json!({
            "available": self.helper.is_some(),
            "saved": *lock(&self.saved),
            "apply": *self.apply.lock().unwrap_or_else(|e| e.into_inner()),
            "service": self.service_status(),
        })
    }
    /// Status published by the protected service; never trusted for control.
    pub fn service_status(&self) -> Value {
        self.status_path
            .as_ref()
            .and_then(|path| bounded_read(path, 64 * 1024))
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|value| value["version"] == 1 && value["channels"].is_array())
            .unwrap_or(Value::Null)
    }
    /// The running curves of the service that quiet mode may slow down. The
    /// service checks role, floor and temperature again on its own.
    pub fn quiet_fans(&self, is_fan: impl Fn(&str) -> bool) -> Fans {
        let saved = lock(&self.saved);
        let mut fans = Fans::default();
        if self.helper.is_none() || saved.channels.is_empty() {
            return fans;
        }
        let status = self.service_status();
        let running = |id: &str| {
            status["channels"].as_array().is_some_and(|c| {
                c.iter()
                    .any(|c| c["control_id"] == id && c["state"] == "running")
            })
        };
        for channel in &saved.channels {
            if !running(&channel.control_id)
                || !is_fan(&channel.control_id)
                || !can_slow(&channel.curve)
            {
                continue;
            }
            fans.count += 1;
            fans.key += &json!(channel).to_string();
            fans.sensors.extend(
                channel
                    .temperature_id
                    .split(',')
                    .map(|id| (id.to_owned(), channel.curve.critical_c)),
            );
        }
        fans
    }
    /// Called with every quiet mode check. Asks the service without blocking;
    /// `false` once it refused.
    pub fn follow_quiet(&self, quiet: bool) -> bool {
        let Some(helper) = self.helper.clone() else {
            return true;
        };
        let mut lease = lock(&self.quiet);
        if lease.busy {
            return true;
        }
        if std::mem::take(&mut lease.refused) && quiet {
            lease.asked = None;
            return false;
        }
        let due = match lease.asked {
            None => quiet,
            Some(at) => !quiet || at.elapsed() >= QUIET_RENEWAL,
        };
        if !due {
            return true;
        }
        lease.asked = quiet.then(Instant::now);
        lease.busy = true;
        let shared = self.quiet.clone();
        let spawned = std::thread::Builder::new()
            .name("cooling-quiet".into())
            .spawn(move || {
                let action = if quiet { "quiet" } else { "normal" };
                let reply = ask_service(&helper, action, "background_quiet");
                if let Err(error) = &reply {
                    tracing::warn!(%error, action, "quiet mode in the fan service");
                }
                let mut lease = lock(&shared);
                lease.busy = false;
                lease.refused = quiet && reply != Ok(true);
            });
        if spawned.is_err() {
            lease.busy = false;
            lease.refused = quiet;
        }
        true
    }
    /// Validate every channel (caller resolves policies), persist the request
    /// locally and start the elevated hand-over in the background.
    pub fn apply(&mut self, request: BackgroundRequest, entries: Vec<Value>) -> Result<(), String> {
        let helper = self
            .helper
            .clone()
            .ok_or("Background control requires the optional mainboard provider on Windows")?;
        if request.channels.len() > MAX_CHANNELS || entries.len() != request.channels.len() {
            return Err(format!("At most {MAX_CHANNELS} background channels"));
        }
        {
            let mut state = self.apply.lock().unwrap_or_else(|e| e.into_inner());
            if state.state == "applying" {
                return Err("A background configuration is already being applied".into());
            }
            state.state = "applying";
            state.error = None;
        }
        let document = json!({"version": 1, "channels": entries});
        if let Some(path) = &self.path {
            store(path, &request)?;
        }
        let before = std::mem::replace(&mut *lock(&self.saved), request);
        let (saved, path) = (self.saved.clone(), self.path.clone());
        let encoded = base64_encode(document.to_string().as_bytes());
        let state = self.apply.clone();
        std::thread::Builder::new()
            .name("cooling-background-apply".into())
            .spawn(move || {
                let result = run_helper(&helper, &encoded);
                if matches!(&result, Err(error) if error != TIMED_OUT) {
                    // The service still runs the old set.
                    if let Some(path) = &path {
                        let _ = store(path, &before);
                    }
                    *lock(&saved) = before;
                }
                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                match result {
                    Ok(()) => {
                        state.state = "applied";
                        state.error = None;
                    }
                    Err(error) => {
                        state.state = "failed";
                        state.error = Some(error);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Pause/resume all background fan channels in the protected service (no UAC:
/// pausing only returns channels to firmware, resuming restarts the already
/// authorized configuration). Returns the service's paused state.
pub fn set_paused(helper: &std::path::Path, paused: bool) -> Result<bool, String> {
    let action = if paused { "pause" } else { "resume" };
    ask_service(helper, action, "background_paused")
}

/// One request to the protected service, answered with one flag.
fn ask_service(helper: &std::path::Path, action: &str, flag: &str) -> Result<bool, String> {
    let mut command = std::process::Command::new(helper);
    command
        .args(["--background", action])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .map_err(|error| format!("Fan service unreachable: {error}"))?;
    if !output.status.success() {
        return Err("The protected fan service did not accept the request".into());
    }
    let reply: Value = serde_json::from_slice(output.stdout.trim_ascii())
        .map_err(|_| "Invalid reply from the protected fan service")?;
    reply[flag]
        .as_bool()
        .ok_or_else(|| "Invalid reply from the protected fan service".into())
}

fn run_helper(helper: &std::path::Path, encoded: &str) -> Result<(), String> {
    let mut command = std::process::Command::new(helper);
    command
        .args(["--request-background-config", encoded])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Background configuration failed: {error}"))?;
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() {
                Ok(())
            } else {
                Err("Background configuration was refused or cancelled".into())
            };
        }
        if started.elapsed() > std::time::Duration::from_secs(125) {
            // Do not kill: the elevated child may still publish its result.
            return Err(TIMED_OUT.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use freergb_control::channels::ChannelRole;
    use freergb_control::fan_support::{ChannelEvidence, SupportTier};

    fn channel(minimum: f32) -> BackgroundChannel {
        let mut curve = FanCurve {
            minimum_percent: minimum,
            ..FanCurve::default()
        };
        for point in &mut curve.points {
            point.duty_percent = point.duty_percent.max(minimum);
        }
        BackgroundChannel {
            control_id: "/lpc/it8689e/0/control/1".into(),
            temperature_id: "/lpc/it8689e/0/temperature/0".into(),
            rpm_id: "/lpc/it8689e/0/fan/1".into(),
            curve,
            confirmed_fan: true,
        }
    }
    fn policy(capability: SupportTier, test: bool, unlocked: bool) -> SessionPolicy {
        SessionPolicy {
            capability,
            evidence: ChannelEvidence {
                role: Some(ChannelRole::Fan),
                test_passed: test,
                unlocked,
                pump_confirmed: false,
            },
        }
    }

    #[test]
    fn protected_entries_carry_tier_floor_and_test_evidence() {
        let verified = protected_entry(&channel(40.0), &SessionPolicy::legacy(), None).unwrap();
        assert_eq!(
            (
                &verified["tier"],
                &verified["floor_percent"],
                &verified["critical_c"]
            ),
            (&json!("verified"), &json!(40), &json!(85))
        );
        assert!(protected_entry(
            &channel(40.0),
            &policy(SupportTier::LhmSupported, false, false),
            None
        )
        .is_err());
        let bands = vec![(50, 800.0), (100, 1500.0)];
        let tested = protected_entry(
            &channel(40.0),
            &policy(SupportTier::LhmSupported, true, false),
            Some(&bands),
        )
        .unwrap();
        assert_eq!(
            tested["plausibility"][1],
            json!({"duty_percent":100,"rpm":1500.0})
        );
        assert!(protected_entry(
            &channel(0.0),
            &policy(SupportTier::Verified, false, false),
            None
        )
        .is_err());
        let unlocked = protected_entry(
            &channel(0.0),
            &policy(SupportTier::LhmSupported, false, true),
            None,
        )
        .unwrap();
        assert_eq!(
            (&unlocked["tier"], &unlocked["floor_percent"]),
            (&json!("unrestricted"), &json!(0))
        );
        let mut unconfirmed = channel(40.0);
        unconfirmed.confirmed_fan = false;
        assert!(protected_entry(&unconfirmed, &SessionPolicy::legacy(), None).is_err());
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    /// A helper script that writes down what it is asked.
    #[cfg(unix)]
    fn service(name: &str, reply: &str) -> (PathBuf, Background) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("freergb-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("helper.sh");
        let script = format!(
            "#!/bin/sh\necho \"$2\" >> {}/asked\necho '{reply}'\n",
            dir.display()
        );
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Busy while a process another test starts right now still holds the file.
        while std::process::Command::new(&helper).output().is_err() {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(dir.join("asked")).unwrap();
        (dir, Background::default().enable(helper))
    }
    /// A service that runs one curve.
    #[cfg(unix)]
    pub(crate) fn running_service(
        name: &str,
        accepts: bool,
        control: &str,
        temperature: &str,
    ) -> (PathBuf, Background) {
        let reply = json!({"version": 1, "background_quiet": accepts}).to_string();
        let (dir, mut background) = service(name, &reply);
        let mut entry = channel(40.0);
        entry.control_id = control.into();
        entry.temperature_id = temperature.into();
        lock(&background.saved).channels = vec![entry];
        let status = dir.join("status.json");
        let running =
            json!({"version": 1, "channels": [{"control_id": control, "state": "running"}]});
        std::fs::write(&status, running.to_string()).unwrap();
        background.status_path = Some(status);
        (dir, background)
    }
    #[cfg(unix)]
    fn settle(background: &Background) {
        for _ in 0..500 {
            if !lock(&background.quiet).busy {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the helper did not answer");
    }

    #[test]
    #[cfg(unix)]
    fn quiet_mode_is_renewed_and_given_back() {
        let (dir, background) = service("quiet-lease", r#"{"version":1,"background_quiet":true}"#);
        let asked = || std::fs::read_to_string(dir.join("asked")).unwrap_or_default();
        assert!(background.follow_quiet(false));
        settle(&background);
        assert_eq!(asked(), "", "nothing to ask without quiet mode");
        for _ in 0..3 {
            assert!(background.follow_quiet(true));
            settle(&background);
        }
        assert_eq!(asked(), "quiet\n", "one request is enough for a while");
        lock(&background.quiet).asked = Instant::now().checked_sub(QUIET_RENEWAL);
        assert!(background.follow_quiet(true));
        settle(&background);
        assert_eq!(asked(), "quiet\nquiet\n");
        for _ in 0..2 {
            assert!(background.follow_quiet(false));
            settle(&background);
        }
        assert_eq!(asked(), "quiet\nquiet\nnormal\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn an_older_service_refuses_quiet_mode() {
        let (dir, background) = service("quiet-old", r#"{"version":1,"background_paused":false}"#);
        assert!(background.follow_quiet(true));
        settle(&background);
        assert!(!background.follow_quiet(true));
        assert!(background.follow_quiet(false), "reported once");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_running_curves_of_fans_count_for_quiet_mode() {
        let path =
            std::env::temp_dir().join(format!("freergb-quiet-status-{}", std::process::id()));
        let mut flat = channel(40.0);
        flat.control_id = "/lpc/it8689e/0/control/2".into();
        for point in &mut flat.curve.points {
            point.duty_percent = 40.0;
        }
        let mut background = Background::default().enable("helper".into());
        background.status_path = Some(path.clone());
        lock(&background.saved).channels = vec![channel(40.0), flat];
        let status = |state: &str| {
            let entry = |n: u8| json!({"control_id": format!("/lpc/it8689e/0/control/{n}"), "state": state});
            std::fs::write(
                &path,
                json!({"version": 1, "channels": [entry(1), entry(2)]}).to_string(),
            )
            .unwrap();
        };
        status("running");
        let fans = background.quiet_fans(|_| true);
        assert_eq!(fans.count, 1, "a flat curve cannot get slower");
        assert_eq!(fans.sensors[0].0, "/lpc/it8689e/0/temperature/0");
        assert_eq!(background.quiet_fans(|_| false).count, 0, "pumps");
        status("suspended");
        assert_eq!(background.quiet_fans(|_| true).count, 0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_refused_change_keeps_what_the_service_runs() {
        let path =
            std::env::temp_dir().join(format!("freergb-background-{}.json", std::process::id()));
        let run = |helper: &str, background: Background| {
            let mut background = background.enable(helper.into());
            let request = BackgroundRequest {
                channels: vec![channel(40.0)],
            };
            let entries = vec![Value::Null];
            background.apply(request, entries).unwrap();
            while background.view()["apply"]["state"] == "applying" {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            background
        };
        let saved = |b: &Background| b.view()["saved"]["channels"].as_array().unwrap().len();
        let refused = run("/bin/false", Background::default().with_file(path.clone()));
        assert_eq!(saved(&refused), 0);
        assert_eq!(saved(&Background::default().with_file(path.clone())), 0);
        let accepted = run("/bin/true", refused);
        assert_eq!(saved(&accepted), 1);
        assert_eq!(saved(&Background::default().with_file(path.clone())), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn apply_without_provider_is_refused() {
        let mut background = Background::default();
        assert!(background
            .apply(BackgroundRequest::default(), Vec::new())
            .is_err());
        assert_eq!(background.view()["available"], false);
    }
}
