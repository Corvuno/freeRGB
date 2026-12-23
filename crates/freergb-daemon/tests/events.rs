//! `events.subscribe` and `frames.push` through the real connection handler.

use freergb_core::{LedLayout, Rgb};
use freergb_daemon::engine::Engine;
use freergb_daemon::{api, lock, SharedEngine};
use freergb_device_api::VirtualDevice;
use freergb_effects::EffectSpec;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn engine() -> (SharedEngine, String) {
    let mut engine = Engine::new(EffectSpec::Solid { color: Rgb::RED }, 30);
    let device = VirtualDevice::new("Strip", LedLayout::strip(2));
    engine.add_device(Box::new(device));
    let id = engine.devices()[0].info.id.0.clone();
    let engine: SharedEngine = Arc::new(Mutex::new(engine));
    wait_for(&engine, &id, "ff0000ff0000");
    (engine, id)
}

fn call(engine: &SharedEngine, method: &str, params: Value) -> Value {
    let line = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
    serde_json::from_str(&api::handle_line(engine, &line).line).unwrap()
}

/// Ticks until the device was sent `pixels`.
fn wait_for(engine: &SharedEngine, id: &str, pixels: &str) {
    // Frames are only kept while someone is subscribed.
    let watcher = api::handle_line(
        engine,
        r#"{"id":1,"method":"events.subscribe","params":{"topics":["frames"]}}"#,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        lock(engine).tick(Instant::now());
        let shown = lock(engine).shown_frames();
        if shown.iter().any(|(device, frame)| {
            device == id && freergb_daemon::external::encode_pixels(frame.colors()) == pixels
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "never showed {pixels}: {shown:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(watcher);
}

#[test]
fn pushed_frames_replace_the_effect_until_they_expire_or_are_released() {
    let (engine, id) = engine();
    let pushed = call(
        &engine,
        "frames.push",
        json!({"device":id,"pixels":"00ff000000ff","hold_ms":10000}),
    );
    assert_eq!(pushed["result"], true);
    wait_for(&engine, &id, "00ff000000ff");
    assert_eq!(
        call(&engine, "frames.release", json!({}))["result"]["released"],
        1
    );
    wait_for(&engine, &id, "ff0000ff0000");

    call(
        &engine,
        "frames.push",
        json!({"canvas":{"width":2,"height":1},"pixels":"0000ff00ff00","hold_ms":200}),
    );
    wait_for(&engine, &id, "0000ff00ff00");
    wait_for(&engine, &id, "ff0000ff0000");
}

#[test]
fn pushes_outside_the_limits_are_refused() {
    let (engine, id) = engine();
    for params in [
        json!({"device":id,"pixels":"00ff00"}),
        json!({"device":id,"pixels":"zz0000000000"}),
        json!({"device":id,"pixels":"00ff000000ff","hold_ms":10}),
        json!({"device":id,"pixels":"00ff000000ff","hold_ms":60000}),
        json!({"canvas":{"width":161,"height":1},"pixels":""}),
        json!({"canvas":{"width":1,"height":101},"pixels":""}),
        json!({"pixels":"000000"}),
    ] {
        let reply = call(&engine, "frames.push", params.clone());
        assert_eq!(reply["error"]["code"], -32602, "{params}");
    }
    let reply = call(&engine, "frames.push", json!({"device":"nope","pixels":""}));
    assert_eq!(reply["error"]["code"], -32004);
    let layout = call(&engine, "devices.layout", json!({"id":id}));
    assert_eq!(layout["result"]["leds"].as_array().unwrap().len(), 2);
}

#[test]
fn subscriptions_are_validated_and_limited() {
    let (engine, _) = engine();
    for params in [
        json!({}),
        json!({"topics":[]}),
        json!({"topics":["nope"]}),
        json!({"topics":["frames"],"frame_rate":31}),
    ] {
        let reply = call(&engine, "events.subscribe", params.clone());
        assert_eq!(reply["error"]["code"], -32602, "{params}");
    }
    let line = r#"{"id":1,"method":"events.subscribe","params":{"topics":["lighting"]}}"#;
    let held: Vec<_> = (0..freergb_daemon::events::MAX_SUBSCRIBERS)
        .map(|_| api::handle_line(&engine, line))
        .collect();
    assert!(held.iter().all(|r| r.subscription.is_some()));
    let refused: Value = serde_json::from_str(&api::handle_line(&engine, line).line).unwrap();
    assert_eq!(refused["error"]["code"], -32005);
    drop(held);
    assert!(api::handle_line(&engine, line).subscription.is_some());
}
