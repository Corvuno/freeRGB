//! The shipped API-2 examples with synthetic sound, screen and temperatures.
use freergb_core::{AudioFeatures, Canvas, Rgb, ScreenFrame, Temperatures};
use freergb_effect_host::{
    inputs::{Inputs, Permission},
    marketplace::{Catalog, Entry},
    runtime::WasmEffect,
};
use freergb_effects::EffectContext;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

fn entry(id: &str) -> Entry {
    Catalog::parse(include_bytes!("../../../effects/catalog.json"))
        .unwrap()
        .effects
        .into_iter()
        .find(|e| e.id == id)
        .unwrap()
}
fn frame(
    id: &str,
    change: &[(&str, f64)],
    context: &EffectContext,
    time: f64,
    (w, h): (usize, usize),
) -> Canvas {
    let entry = entry(id);
    let contract = entry.contract().unwrap();
    let bytes = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../effects/packages")
            .join(&entry.artifact.url),
    )
    .unwrap();
    let values = change.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
    let values = entry.values(&values).unwrap();
    let mut effect =
        WasmEffect::load_with(&bytes, &values, &contract, WasmEffect::fault()).unwrap();
    let mut canvas = Canvas::new(w, h);
    effect
        .frame(
            Duration::from_secs_f64(time),
            &mut canvas,
            &Inputs::collect(context, &contract.permissions),
        )
        .unwrap();
    canvas
}
fn shared<T>(value: T) -> Option<Arc<Mutex<T>>> {
    Some(Arc::new(Mutex::new(value)))
}
fn audio(bands: [f32; 8]) -> EffectContext {
    EffectContext {
        audio: shared(AudioFeatures { level: 0.5, bands }),
        ..Default::default()
    }
}
fn screen(pixels: Vec<Rgb>, width: usize) -> EffectContext {
    EffectContext {
        screen: shared(ScreenFrame {
            width,
            height: pixels.len() / width,
            pixels,
        }),
        ..Default::default()
    }
}
fn cpu(celsius: f32) -> EffectContext {
    EffectContext {
        temperatures: shared(Temperatures {
            cpu: Some(celsius),
            ..Default::default()
        }),
        ..Default::default()
    }
}
fn light(c: Rgb) -> u32 {
    u32::from(c.r) + u32::from(c.g) + u32::from(c.b)
}

#[test]
fn there_is_one_example_per_permission() {
    let all = Catalog::parse(include_bytes!("../../../effects/catalog.json")).unwrap();
    for permission in Permission::ALL {
        assert!(all
            .effects
            .iter()
            .any(|e| e.contract().unwrap().permissions == [permission]));
    }
    assert_eq!(all.effects.iter().filter(|e| e.api == 1).count(), 28);
}

#[test]
fn sound_moves_the_bars_and_silence_is_dark() {
    let mut bands = [0.0; 8];
    let silent = frame("klangbild", &[], &audio(bands), 1.0, (64, 32));
    assert_eq!(silent, Canvas::new(64, 32));
    bands[7] = 0.6;
    let treble = frame("klangbild", &[], &audio(bands), 1.0, (64, 32));
    assert!(light(treble.get(63, 31).unwrap()) > 150);
    assert_eq!(light(treble.get(2, 31).unwrap()), 0);
    bands = [0.0; 8];
    bands[0] = 0.6;
    let bass = frame("klangbild", &[], &audio(bands), 1.0, (64, 32));
    assert!(light(bass.get(2, 31).unwrap()) > 150);
    assert!(light(bass.get(63, 31).unwrap()) > 0, "bass lights the back");
    // Strips have no room for bars; both directions still react.
    for size in [(1, 1), (30, 1), (1, 30)] {
        let loud = frame("klangbild", &[], &audio([0.7; 8]), 1.0, size);
        assert!(light(loud.get(size.0 - 1, size.1 - 1).unwrap()) > 150);
    }
}

#[test]
fn screen_colours_keep_their_place() {
    let picture = (0..36)
        .flat_map(|_| (0..64).map(|x| if x < 32 { Rgb::RED } else { Rgb::BLUE }))
        .collect();
    let out = frame("bildfluss", &[], &screen(picture, 64), 1.0, (64, 32));
    let (left, right) = (out.get(4, 16).unwrap(), out.get(60, 16).unwrap());
    assert!(left.r > 90 && left.b == 0, "{left:?}");
    assert!(right.b > 90 && right.r == 0, "{right:?}");
    let black = frame(
        "bildfluss",
        &[],
        &screen(vec![Rgb::BLACK; 4], 2),
        1.0,
        (8, 4),
    );
    assert_eq!(black, Canvas::new(8, 4));
}

#[test]
fn heat_turns_blue_into_red() {
    let at = |celsius| {
        frame("temperaturlicht", &[], &cpu(celsius), 1.0, (8, 4))
            .get(4, 2)
            .unwrap()
    };
    let (cool, warm, hot) = (at(30.0), at(57.0), at(90.0));
    assert!(cool.b > 100 && cool.r < 20, "{cool:?}");
    assert!(warm.g > warm.r && warm.g > warm.b, "{warm:?}");
    assert!(hot.r > 100 && hot.b < 20, "{hot:?}");
    // The graphics card has no reading here, so choosing it shows idle light.
    let missing = frame(
        "temperaturlicht",
        &[("source", 1.0)],
        &cpu(90.0),
        1.0,
        (8, 4),
    );
    assert!(light(missing.get(4, 2).unwrap()) < 120);
}

#[test]
fn every_parameter_works_at_every_size_and_time() {
    let mut context = screen(
        (0..64 * 36)
            .map(|i| Rgb::new((i * 7) as u8, (i * 3) as u8, (i / 9) as u8))
            .collect(),
        64,
    );
    context.audio = audio([0.8, 0.5, 0.4, 0.3, 0.5, 0.2, 0.3, 0.4]).audio;
    context.temperatures = cpu(55.0).temperatures;
    for id in ["klangbild", "bildfluss", "temperaturlicht"] {
        let base = frame(id, &[], &context, 2.0, (32, 16));
        for p in entry(id).parameters {
            let ends = [p.min, p.max].map(|v| {
                for size in [(1, 1), (7, 1), (1, 7), (128, 64), (320, 200)] {
                    for time in [0.0, 3.3, 1e6] {
                        frame(id, &[(&p.key, v)], &context, time, size);
                    }
                }
                frame(id, &[(&p.key, v)], &context, 2.0, (32, 16))
            });
            assert!(
                ends.iter().any(|f| *f != base),
                "{id}: {} does nothing",
                p.key
            );
        }
    }
}
