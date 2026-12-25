//! Real child processes: lifecycle, brokered reports, crash/hang isolation,
//! restart limit and unplug handling.
use freergb_core::{Frame, Rgb};
use freergb_device_api::{DeviceError, DeviceId, HidTransport, RgbDevice, TransportError};
use freergb_module_api::{InterfaceInfo, Zone};
use freergb_modules::host::{Launch, ModuleDevice, MAX_CONSECUTIVE_FAILURES, REQUEST_TIMEOUT};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Default)]
struct Wire {
    written: Arc<Mutex<Vec<Vec<u8>>>>,
    unplugged: Arc<Mutex<bool>>,
    reads: Arc<Mutex<Vec<String>>>,
}

struct Echo(Wire, Option<Vec<u8>>);

impl HidTransport for Echo {
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        if *self.0.unplugged.lock().unwrap() {
            return Err(TransportError::Disconnected);
        }
        self.0.written.lock().unwrap().push(report.to_vec());
        self.1 = Some(report[1..].to_vec());
        Ok(report.len())
    }
    fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> Result<usize, TransportError> {
        let data = self.1.take().unwrap_or_default();
        buf[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }
    fn serial_string(&mut self) -> Result<Option<String>, TransportError> {
        self.0.reads.lock().unwrap().push("serial".into());
        assert!(
            self.0.written.lock().unwrap().is_empty(),
            "probe precedes writes"
        );
        Ok(Some("7D03-test".into()))
    }
    fn product_string(&mut self) -> Result<Option<String>, TransportError> {
        self.0.reads.lock().unwrap().push("product".into());
        Ok(Some("Simulated controller".into()))
    }
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        assert_eq!(buf.len(), 200);
        assert_eq!(buf[0], 0x52);
        assert!(buf[1..].iter().all(|b| *b == 0));
        self.0.reads.lock().unwrap().push("feature:52:200".into());
        buf[..4].copy_from_slice(&[0x52, 1, 2, 3]);
        Ok(4)
    }
    fn output_report_len(&self) -> usize {
        64
    }
    fn input_report_len(&self) -> usize {
        64
    }
}

fn device(mode: &str, wire: &Wire) -> ModuleDevice {
    let dir = std::env::temp_dir().join(format!("freergb-host-{mode}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fixture-mode"), mode).unwrap();
    let launch = Launch {
        module_id: "fixture".into(),
        executable: env!("CARGO_BIN_EXE_freergb-module-fixture").into(),
        directory: dir,
    };
    let interface = InterfaceInfo {
        vid: 1,
        pid: 2,
        interface: 0,
        usage_page: 1,
        usage: 2,
        product: None,
    };
    let wire = wire.clone();
    let mut device = ModuleDevice::new(
        DeviceId("module:fixture:test".into()),
        "Fixture".into(),
        launch,
        interface,
        Box::new(move || Ok(Box::new(Echo(wire.clone(), None)) as Box<dyn HidTransport>)),
    );
    // Tests never consult the machine's registry/sysfs.
    device.set_platform_identity(freergb_module_api::PlatformIdentity::default());
    device
}

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

fn fixture_platform() -> freergb_module_api::PlatformIdentity {
    freergb_module_api::PlatformIdentity {
        board_vendor: Some("Fixture Vendor".into()),
        board_name: Some("Fixture Board A (FB-1)".into()),
        product: Some("Fixture Product".into()),
    }
}

#[test]
fn host_platform_snapshot_gates_real_child_without_device_writes_on_mismatch() {
    let wire = Wire::default();
    let mut d = device("platform-required", &wire);
    for platform in [
        freergb_module_api::PlatformIdentity::default(),
        freergb_module_api::PlatformIdentity {
            board_name: Some("fixture board a (fb-1)".into()),
            ..fixture_platform()
        },
        freergb_module_api::PlatformIdentity {
            board_name: Some("Fixture Board A (FB-1) extra".into()),
            ..fixture_platform()
        },
    ] {
        d.set_platform_identity(platform);
        assert!(d.connect().is_err());
        assert!(wire.written.lock().unwrap().is_empty());
    }
    d.set_platform_identity(fixture_platform());
    d.connect().unwrap();
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    d.disconnect(None).unwrap();
    assert_eq!(
        *wire.written.lock().unwrap(),
        [vec![0, 0xAB], vec![1, 255, 0, 0, 255, 0, 0], vec![2, 0]]
    );
}

#[test]
fn platform_context_reaches_identify_and_old_host_omission_is_safe() {
    use freergb_module_api::{Identification, Method};
    use freergb_modules::host::Process;
    let dir =
        std::env::temp_dir().join(format!("freergb-platform-identify-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fixture-mode"), "platform-required").unwrap();
    let mut child = Process::spawn(&Launch {
        module_id: "fixture".into(),
        executable: env!("CARGO_BIN_EXE_freergb-module-fixture").into(),
        directory: dir.clone(),
    })
    .unwrap();
    child.hello().unwrap();
    let interface = InterfaceInfo {
        vid: 1,
        pid: 2,
        interface: 0,
        usage_page: 1,
        usage: 2,
        product: None,
    };
    for platform in [None, Some(fixture_platform())] {
        let supported = platform.is_some();
        let value = child
            .request(
                Method::Identify {
                    interface: interface.clone(),
                    platform,
                },
                REQUEST_TIMEOUT,
                &mut None,
            )
            .unwrap();
        let id: Identification = serde_json::from_value(value).unwrap();
        assert_eq!(id.supported, supported);
    }
    // A platform-aware new module also fails closed when an old host omits
    // metadata during initialization; no transport is available in this test.
    let error = child
        .request(
            Method::Initialize {
                interface,
                platform: None,
                zones: None,
                companions: vec![],
            },
            REQUEST_TIMEOUT,
            &mut None,
        )
        .unwrap_err();
    assert_eq!(error.code, freergb_module_api::ErrorCode::Unsupported);
    drop(child);
    std::fs::remove_file(dir.join("fixture-mode")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn periodic_tick_runs_without_frames_and_never_catches_up_in_a_burst() {
    let wire = Wire::default();
    let mut d = device("tick", &wire);
    d.connect().unwrap();
    d.poll().unwrap();
    assert_eq!(wire.written.lock().unwrap().len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(520));
    let start = Instant::now();
    d.poll().unwrap();
    assert!(start.elapsed() >= std::time::Duration::from_millis(13));
    d.poll().unwrap();
    assert_eq!(
        *wire.written.lock().unwrap(),
        vec![vec![0, 0xAB], vec![3, 0xAB], vec![4, 0xCD]]
    );
    // Frames do not reset the maintenance schedule.
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(520));
    d.poll().unwrap();
    assert_eq!(wire.written.lock().unwrap().len(), 6);
    d.disconnect(None).unwrap();
    d.poll().unwrap();
    assert_eq!(wire.written.lock().unwrap().len(), 7);
}

#[test]
fn host_rejects_out_of_range_tick_intervals() {
    for mode in ["tick-fast", "tick-slow"] {
        let mut d = device(mode, &Wire::default());
        assert!(d.connect().is_err());
        assert!(d
            .last_error()
            .unwrap()
            .message
            .contains("invalid tick interval"));
    }
    let mut d = device("tick-max", &Wire::default());
    d.connect().unwrap();
    d.disconnect(None).unwrap();
}

#[test]
fn sequence_delay_budget_faults_before_the_frame_write() {
    let wire = Wire::default();
    let mut d = device("delay-budget", &wire);
    d.connect().unwrap();
    assert!(d.push_frame(&Frame::solid(2, RED)).is_err());
    assert!(d.last_error().unwrap().message.contains("sequence delay"));
    assert_eq!(*wire.written.lock().unwrap(), vec![vec![0, 0xAB]]);
}

#[test]
fn tick_error_and_hang_fault_the_device() {
    for mode in ["tick-error", "tick-hang"] {
        let mut d = device(mode, &Wire::default());
        d.connect().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(520));
        assert!(d.poll().is_err());
        assert!(matches!(
            d.status(),
            freergb_device_api::DeviceStatus::Faulted(_)
        ));
    }
}

#[test]
fn frames_are_bundled_brokered_and_shutdown_releases() {
    let wire = Wire::default();
    let mut d = device("ok", &wire);
    d.connect().unwrap();
    assert_eq!(d.info().name, "Fixture Mouse");
    assert_eq!(d.layout().leds.len(), 2);
    d.push_frame(&Frame::from_colors(vec![RED, Rgb { r: 1, g: 2, b: 3 }]))
        .unwrap();
    assert!(
        d.push_frame(&Frame::from_colors(vec![RED])).is_err(),
        "frame size checked by host"
    );
    d.disconnect(Some(RED)).unwrap();
    let w = wire.written.lock().unwrap().clone();
    assert_eq!(
        w,
        vec![vec![0, 0xAB], vec![1, 255, 0, 0, 1, 2, 3], vec![2, 255]],
        "one report per frame, not per LED"
    );
}

#[test]
fn optional_zone_configuration_reaches_module_and_changes_layout() {
    let wire = Wire::default();
    let mut d = device("ok", &wire);
    d.set_zones(Some(vec![
        Zone {
            name: "Header 1".into(),
            leds: 12,
        },
        Zone {
            name: "Header 2".into(),
            leds: 3,
        },
    ]));
    d.connect().unwrap();
    assert_eq!(d.layout().leds.len(), 15);
}

#[test]
fn crash_and_hang_fault_only_this_device_and_restarts_are_limited() {
    let wire = Wire::default();
    let mut crash = device("crash-frame", &wire);
    crash.connect().unwrap();
    assert!(crash.push_frame(&Frame::solid(2, RED)).is_err());
    assert!(crash.connect().is_ok(), "fresh process after a crash");
    let mut hang = device("hang-frame", &wire);
    hang.connect().unwrap();
    let start = Instant::now();
    assert!(hang.push_frame(&Frame::solid(2, RED)).is_err());
    assert!(start.elapsed() < REQUEST_TIMEOUT * 2, "deadline enforced");
    let mut refuse = device("refuse", &wire);
    for _ in 0..MAX_CONSECUTIVE_FAILURES {
        assert!(matches!(refuse.connect(), Err(DeviceError::Protocol(_))));
    }
    assert!(
        matches!(refuse.connect(), Err(DeviceError::Refused(_))),
        "gives up instead of looping"
    );
    let mut asleep = device("asleep", &wire);
    for _ in 0..MAX_CONSECUTIVE_FAILURES + 2 {
        assert!(
            matches!(
                asleep.connect(),
                Err(DeviceError::Transport(TransportError::Timeout))
            ),
            "a sleeping device is asked again"
        );
    }
    let mut bad = device("bad-layout", &wire);
    assert!(bad.connect().is_err(), "empty layout rejected");
}

#[test]
fn unplugged_device_is_reported_gone() {
    let wire = Wire::default();
    let mut d = device("ok", &wire);
    d.connect().unwrap();
    *wire.unplugged.lock().unwrap() = true;
    let error = d.push_frame(&Frame::solid(2, RED)).unwrap_err();
    assert!(error.is_gone(), "{error}");
}

fn probe_policy() -> freergb_module_api::probe::Policy {
    freergb_module_api::probe::Policy {
        version: 1,
        serial: true,
        product: true,
        features: vec![freergb_module_api::probe::Feature {
            report_id: 0x52,
            max_len: 200,
        }],
    }
}

#[test]
fn read_only_probe_runs_in_child_before_initialize_and_repeats_on_reconnect() {
    let wire = Wire::default();
    let mut d = device("probe-ok", &wire);
    d.set_probe_policy(Some(probe_policy()));
    d.connect().unwrap();
    assert_eq!(
        *wire.reads.lock().unwrap(),
        ["serial", "product", "feature:52:200"]
    );
    assert_eq!(
        d.info().serial,
        None,
        "serial stays out of device diagnostics"
    );
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    d.disconnect(None).unwrap();
    wire.written.lock().unwrap().clear();
    d.connect().unwrap();
    assert_eq!(wire.reads.lock().unwrap().len(), 6);
    d.disconnect(None).unwrap();
}

#[test]
fn probe_refusal_and_denied_feature_never_initialize_or_write() {
    for (mode, max_len) in [("probe-refuse", 200), ("probe-denied", 199)] {
        let wire = Wire::default();
        let mut d = device(mode, &wire);
        let mut policy = probe_policy();
        policy.features[0].max_len = max_len;
        d.set_probe_policy(Some(policy));
        assert!(d.connect().is_err());
        assert!(wire.written.lock().unwrap().is_empty());
        assert_eq!(d.info().serial, None);
        if max_len == 199 {
            assert_eq!(*wire.reads.lock().unwrap(), ["serial", "product"]);
        }
    }
}

#[test]
fn module_probe_errors_do_not_expose_serial_in_device_diagnostics() {
    let wire = Wire::default();
    let mut d = device("probe-error", &wire);
    d.set_probe_policy(Some(probe_policy()));
    let error = d.connect().unwrap_err();
    assert!(!error.to_string().contains("7D03-test"));
    assert!(!format!("{:?} {:?}", d.status(), d.last_error()).contains("7D03-test"));
    assert!(wire.written.lock().unwrap().is_empty());
}

#[test]
fn hardware_modes_are_volatile_until_confirmed_save_and_direct_resumes_frames() {
    use serde_json::json;
    let wire = Wire::default();
    let mut d = device("hardware-modes", &wire);
    assert!(d.hardware_mode_command(json!({"op":"list"})).is_err());
    d.connect().unwrap();
    let catalog = d.hardware_mode_command(json!({"op":"list"})).unwrap();
    assert_eq!(catalog["catalog"]["version"], 1);
    assert_eq!(catalog["catalog"]["modes"][0]["value"], 7);
    let command = json!({"op":"set", "selection": {
        "id":"wave", "speed":3, "direction":1, "brightness":75,
        "color_type":2, "colors":[{"r":10,"g":20,"b":30}]
    }});
    let mut invalid = command.clone();
    invalid["selection"]["speed"] = json!(6);
    assert!(d.hardware_mode_command(invalid).is_err());
    assert!(d
        .hardware_mode_command(json!({"op":"save", "confirmed":true}))
        .is_err());
    assert_eq!(wire.written.lock().unwrap().len(), 1);
    let selected = d.hardware_mode_command(command.clone()).unwrap();
    assert_eq!(selected["active"], command["selection"]);
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    assert!(d
        .hardware_mode_command(json!({"op":"save", "confirmed":false}))
        .is_err());
    assert!(d.hardware_mode_command(json!({"op":"save"})).is_err());
    assert_eq!(
        *wire.written.lock().unwrap(),
        [vec![0, 0xAB], vec![3, 7, 3, 1, 75, 1, 10, 20, 30]]
    );
    d.hardware_mode_command(json!({"op":"save", "confirmed":true}))
        .unwrap();
    d.hardware_mode_command(json!({"op":"direct"})).unwrap();
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    d.disconnect(None).unwrap();
    assert_eq!(
        *wire.written.lock().unwrap(),
        [
            vec![0, 0xAB],
            vec![3, 7, 3, 1, 75, 1, 10, 20, 30],
            vec![5],
            vec![4],
            vec![1, 255, 0, 0, 255, 0, 0],
            vec![2, 0]
        ]
    );
    d.connect().unwrap();
    assert!(d.hardware_mode_command(json!({"op":"list"})).unwrap()["active"].is_null());
    d.disconnect(None).unwrap();
    let mut legacy = device("ok", &Wire::default());
    legacy.connect().unwrap();
    assert!(legacy.hardware_mode_command(json!({"op":"list"})).is_err());
    legacy.push_frame(&Frame::solid(2, RED)).unwrap();
    legacy.disconnect(None).unwrap();
}

#[test]
fn sdk_enforces_version_initialization_and_confirmation_even_without_host_validation() {
    use freergb_module_api::{modes, Method};
    use freergb_modules::host::Process;
    let wire = Wire::default();
    let dir = std::env::temp_dir().join(format!("freergb-mode-sdk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fixture-mode"), "hardware-modes").unwrap();
    let mut child = Process::spawn(&Launch {
        module_id: "fixture".into(),
        executable: env!("CARGO_BIN_EXE_freergb-module-fixture").into(),
        directory: dir.clone(),
    })
    .unwrap();
    child.hello().unwrap();
    let mut transport = Some(Box::new(Echo(wire.clone(), None)) as Box<dyn HidTransport>);
    let list = Method::HardwareModes {
        version: 1,
        command: modes::Command::List,
    };
    assert!(child
        .request(list.clone(), REQUEST_TIMEOUT, &mut transport)
        .is_err());
    child
        .request(
            Method::Initialize {
                interface: InterfaceInfo {
                    vid: 1,
                    pid: 2,
                    interface: 0,
                    usage_page: 1,
                    usage: 2,
                    product: None,
                },
                platform: None,
                zones: None,
                companions: vec![],
            },
            REQUEST_TIMEOUT,
            &mut transport,
        )
        .unwrap();
    assert!(child
        .request(
            Method::HardwareModes {
                version: 2,
                command: modes::Command::List
            },
            REQUEST_TIMEOUT,
            &mut transport
        )
        .is_err());
    child
        .request(list, REQUEST_TIMEOUT, &mut transport)
        .unwrap();
    assert!(child
        .request(
            Method::HardwareModes {
                version: 1,
                command: modes::Command::Save { confirmed: false }
            },
            REQUEST_TIMEOUT,
            &mut transport
        )
        .is_err());
    assert_eq!(*wire.written.lock().unwrap(), [vec![0, 0xAB]]);
    let selection = modes::Selection {
        id: "wave".into(),
        speed: Some(2),
        direction: Some(0),
        brightness: Some(25),
        color_type: 2,
        colors: vec![RED],
    };
    child
        .request(
            Method::HardwareModes {
                version: 1,
                command: modes::Command::Set {
                    selection: selection.clone(),
                },
            },
            REQUEST_TIMEOUT,
            &mut transport,
        )
        .unwrap();
    assert!(child
        .request(
            Method::Frame {
                rgb: freergb_module_api::pack_rgb(&[RED, RED])
            },
            REQUEST_TIMEOUT,
            &mut transport
        )
        .is_err());
    assert!(child
        .request(
            Method::HardwareModes {
                version: 1,
                command: modes::Command::Save { confirmed: false }
            },
            REQUEST_TIMEOUT,
            &mut transport
        )
        .is_err());
    assert!(child
        .request(
            Method::HardwareModes {
                version: 1,
                command: modes::Command::Set {
                    selection: modes::Selection {
                        speed: Some(9),
                        ..selection
                    }
                }
            },
            REQUEST_TIMEOUT,
            &mut transport
        )
        .is_err());
    assert_eq!(
        *wire.written.lock().unwrap(),
        [vec![0, 0xAB], vec![3, 7, 2, 0, 25, 1, 255, 0, 0]]
    );
    child
        .request(
            Method::HardwareModes {
                version: 1,
                command: modes::Command::Direct,
            },
            REQUEST_TIMEOUT,
            &mut transport,
        )
        .unwrap();
    child
        .request(
            Method::Shutdown { final_color: None },
            REQUEST_TIMEOUT,
            &mut transport,
        )
        .unwrap();
    drop(child);
    std::fs::remove_file(dir.join("fixture-mode")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

type Opener = freergb_modules::host::Opener;

fn port(wire: &Wire) -> Opener {
    let wire = wire.clone();
    Box::new(move || Ok(Box::new(Echo(wire.clone(), None)) as Box<dyn HidTransport>))
}

#[test]
fn companion_calls_reach_only_their_own_interface() {
    let (main, led) = (Wire::default(), Wire::default());
    let mut d = device("companion", &main);
    d.set_companions(vec![(1, port(&led))]);
    d.connect().unwrap();
    d.push_frame(&Frame::solid(2, RED)).unwrap();
    d.disconnect(None).unwrap();
    assert_eq!(
        *main.written.lock().unwrap(),
        [vec![0, 0xAB], vec![1, 255, 0, 0, 255, 0, 0], vec![2, 0]]
    );
    assert_eq!(
        *led.written.lock().unwrap(),
        [vec![0, 0xCD], vec![7, 255, 0, 0]]
    );
}

#[test]
fn unpermitted_companion_port_never_reaches_a_device() {
    let (main, led) = (Wire::default(), Wire::default());
    let mut d = device("companion-rogue", &main);
    d.set_companions(vec![(1, port(&led))]);
    assert!(d.connect().is_err());
    let message = &d.last_error().unwrap().message;
    assert!(message.contains("not permitted"), "{message}");
    assert!(main.written.lock().unwrap().is_empty());
    assert!(led.written.lock().unwrap().is_empty());
}

#[test]
fn device_with_a_missing_companion_is_not_started_at_all() {
    let main = Wire::default();
    let mut d = device("companion", &main);
    d.set_companions(vec![
        (1, port(&Wire::default())),
        (
            2,
            Box::new(|| Err(DeviceError::Refused("ambiguous".into()))),
        ),
    ]);
    assert!(matches!(d.connect(), Err(DeviceError::Refused(_))));
    assert!(main.written.lock().unwrap().is_empty());
}

#[test]
fn module_and_package_must_agree_on_the_companion_protocol() {
    // An API 5 module in a package without permission (or on an old host).
    let wire = Wire::default();
    let mut d = device("companion", &wire);
    assert!(d.connect().is_err());
    // An API 1 module in an API 5 package.
    let mut d = device("ok", &wire);
    d.set_companions(vec![(1, port(&wire))]);
    assert!(d.connect().is_err());
    assert!(wire.written.lock().unwrap().is_empty());
}
