//! Effects for single devices and zones.
//!
//! The main effect covers everything. A device can have an effect of its own,
//! and so can a zone, which is a named group of its LEDs. The most specific one
//! wins: zone, then device, then main effect. Equal effects share one running
//! instance, so devices with the same effect stay in step.

use freergb_core::{Canvas, Frame, LedLayout, Orientation, Region, Rgb};
use freergb_effect_host::runtime::Fault;
use freergb_effects::{Effect, EffectContext, EffectSpec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

/// By device id.
pub type Assignments = BTreeMap<String, DeviceEffects>;

pub const MAX_ZONES: usize = 32;
/// Different effects at the same time, over all devices.
pub const MAX_EFFECTS: usize = 64;
/// Each marketplace effect is a process of its own.
pub const MAX_PACKAGES: usize = 4;
const MAX_NAME: usize = 64;
/// More groups than this are single keys rather than zones.
const MAX_SUGGESTED: usize = 16;

/// What the effect is stretched over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    /// The device or zone shows the whole effect.
    #[default]
    Target,
    /// The effect flows across the shared canvas; the device shows the part at
    /// its place, like with the main effect.
    Canvas,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    /// LED indices in layout order, sorted. A LED belongs to at most one zone.
    pub leds: Vec<u16>,
    pub effect: EffectSpec,
    #[serde(default)]
    pub span: Span,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceEffects {
    /// For all LEDs outside the zones; `None` = main effect.
    #[serde(default)]
    pub effect: Option<EffectSpec>,
    #[serde(default)]
    pub span: Span,
    #[serde(default)]
    pub zones: Vec<Zone>,
}

impl DeviceEffects {
    fn specs(&self) -> impl Iterator<Item = &EffectSpec> {
        self.effect
            .iter()
            .chain(self.zones.iter().map(|z| &z.effect))
    }
}

/// A named group of LEDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZoneLeds {
    pub name: String,
    pub leds: Vec<u16>,
}

/// One `device_effects.set` request.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: String,
    /// `None` = the device itself.
    #[serde(default)]
    pub zone: Option<String>,
    /// LEDs of the zone; may be left out for a known or suggested zone.
    #[serde(default)]
    pub leds: Option<Vec<u16>>,
    /// `None` removes the effect.
    pub effect: Option<EffectSpec>,
    #[serde(default)]
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetError {
    Invalid(String),
    NotFound(String),
    Failed(String),
}

/// The different effects among `devices`, in first-use order.
pub fn distinct<'a>(devices: impl Iterator<Item = &'a DeviceEffects>) -> Vec<&'a EffectSpec> {
    let mut specs = Vec::new();
    for spec in devices.flat_map(DeviceEffects::specs) {
        if !specs.contains(&spec) {
            specs.push(spec);
        }
    }
    specs
}

pub fn validate(assignments: &Assignments) -> Result<(), String> {
    for device in assignments.values() {
        for spec in device.specs() {
            spec.validate()?;
        }
        if device.zones.len() > MAX_ZONES {
            return Err(format!("a device can have at most {MAX_ZONES} zones"));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut owners = BTreeMap::new();
        for zone in &device.zones {
            if zone.name.trim().is_empty() || zone.name.chars().count() > MAX_NAME {
                return Err(format!("a zone name needs 1..={MAX_NAME} characters"));
            }
            if !names.insert(&zone.name) {
                return Err(format!("zone {:?} exists twice", zone.name));
            }
            if zone.leds.is_empty() {
                return Err(format!("zone {:?} has no LEDs", zone.name));
            }
            for led in &zone.leds {
                if let Some(owner) = owners.insert(*led, &zone.name) {
                    return Err(format!(
                        "LED {led} is in zone {owner:?} and in zone {:?}",
                        zone.name
                    ));
                }
            }
        }
    }
    let specs = distinct(assignments.values());
    if specs.len() > MAX_EFFECTS {
        return Err(format!(
            "at most {MAX_EFFECTS} different effects can run at the same time"
        ));
    }
    let packages = specs
        .iter()
        .filter(|s| matches!(s, EffectSpec::Marketplace { .. }))
        .count();
    if packages > MAX_PACKAGES {
        return Err(format!(
            "at most {MAX_PACKAGES} different marketplace effects can be assigned to devices"
        ));
    }
    Ok(())
}

/// `assignments` with `change` applied, validated.
pub fn changed(
    assignments: &Assignments,
    change: Change,
    layout: &LedLayout,
) -> Result<Assignments, SetError> {
    let mut next = assignments.clone();
    let device = next.entry(change.id.clone()).or_default();
    match change.zone {
        None if change.leds.is_some() => {
            return Err(SetError::Invalid("leds need a zone name".into()));
        }
        None => {
            device.span = change.effect.as_ref().map_or(Span::Target, |_| change.span);
            device.effect = change.effect;
        }
        Some(name) => {
            let position = device.zones.iter().position(|z| z.name == name);
            match (change.effect, position) {
                (None, Some(position)) => {
                    device.zones.remove(position);
                }
                (None, None) => {}
                (Some(effect), position) => {
                    let mut leds = change
                        .leds
                        .or_else(|| position.map(|p| device.zones[p].leds.clone()))
                        .or_else(|| {
                            suggest_zones(layout)
                                .into_iter()
                                .find(|z| z.name == name)
                                .map(|z| z.leds)
                        })
                        .ok_or_else(|| {
                            SetError::NotFound(format!("no zone {name:?}; pass its leds"))
                        })?;
                    leds.sort_unstable();
                    leds.dedup();
                    if let Some(led) = leds.iter().find(|l| usize::from(**l) >= layout.len()) {
                        return Err(SetError::Invalid(format!(
                            "LED {led} does not exist, the device has {}",
                            layout.len()
                        )));
                    }
                    let zone = Zone {
                        name,
                        leds,
                        effect,
                        span: change.span,
                    };
                    match position {
                        Some(position) => device.zones[position] = zone,
                        None => device.zones.push(zone),
                    }
                }
            }
        }
    }
    if device.effect.is_none() && device.zones.is_empty() {
        next.remove(&change.id);
    }
    validate(&next).map_err(SetError::Invalid)?;
    Ok(next)
}

/// Zones read from the LED names: `Fan 1 LED 3` and `Fan 1: LED 3` both belong
/// to `Fan 1`. Empty when the names do not form at least two usable groups.
pub fn suggest_zones(layout: &LedLayout) -> Vec<ZoneLeds> {
    let mut zones: Vec<ZoneLeds> = Vec::new();
    for (index, led) in layout.leds.iter().enumerate() {
        let name = zone_of(&led.name);
        let Ok(index) = u16::try_from(index) else {
            return Vec::new();
        };
        if name.is_empty() || name.chars().count() > MAX_NAME {
            return Vec::new();
        }
        match zones.iter().position(|z| z.name == name) {
            Some(zone) => zones[zone].leds.push(index),
            None if zones.len() == MAX_SUGGESTED => return Vec::new(),
            None => zones.push(ZoneLeds {
                name: name.to_owned(),
                leds: vec![index],
            }),
        }
    }
    if zones.len() < 2 {
        return Vec::new();
    }
    zones
}

fn zone_of(led: &str) -> &str {
    let separators = |c: char| c.is_whitespace() || matches!(c, ',' | ':' | '-' | '#');
    if let Some((zone, _)) = led.split_once(": ") {
        return zone.trim();
    }
    let rest = led
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches(separators);
    // Only a whole word, so that names merely ending in "led" stay intact.
    match rest.strip_suffix("LED") {
        Some(zone) if zone.is_empty() || zone.ends_with(separators) => {
            zone.trim_end_matches(separators)
        }
        _ => rest,
    }
}

/// What an effect needs from outside its own picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs {
    pub audio: bool,
    pub screen: bool,
    /// Colour of the ripples key presses start on a keyboard that shows it.
    pub ripple: Option<Rgb>,
}

impl Needs {
    pub fn and(self, other: Self) -> Self {
        Self {
            audio: self.audio || other.audio,
            screen: self.screen || other.screen,
            ripple: self.ripple.or(other.ripple),
        }
    }
}

/// One running effect, shared by every device and zone that selected it.
pub struct Running {
    pub spec: EffectSpec,
    effect: Box<dyn Effect>,
    needs: Needs,
    connected: bool,
    /// Set at the first frame.
    start: Option<Instant>,
    canvas: Canvas,
    fault: Fault,
}

impl Running {
    pub fn new(
        spec: EffectSpec,
        effect: Box<dyn Effect>,
        needs: Needs,
        fault: Fault,
        canvas: Canvas,
    ) -> Self {
        Self {
            spec,
            effect,
            needs,
            connected: false,
            start: None,
            canvas,
            fault,
        }
    }

    /// Carries the movement of a previous instance on.
    pub fn resumed(mut self, start: Option<Instant>) -> Self {
        self.start = start;
        self
    }

    pub fn start(&self) -> Option<Instant> {
        self.start
    }

    /// A stopped effect no longer needs anything.
    pub fn needs(&self) -> Needs {
        if self.error().is_some() {
            Needs::default()
        } else {
            self.needs
        }
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn connect(&mut self, ctx: &EffectContext) {
        self.effect.connect(ctx);
        self.connected = true;
    }

    pub fn error(&self) -> Option<String> {
        self.fault.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Renders the pixels at `positions`, or all of them.
    pub fn render(&mut self, now: Instant, positions: Option<Vec<(f32, f32)>>) {
        if self.error().is_some() {
            return;
        }
        let start = *self.start.get_or_insert(now);
        self.canvas.set_sparse(positions);
        self.effect
            .render(now.saturating_duration_since(start), &mut self.canvas);
    }
}

/// The first reason why an effect of this device does not run.
pub fn first_error(device: &DeviceEffects, running: &[Running]) -> Option<String> {
    device
        .specs()
        .filter_map(|spec| running.iter().find(|r| r.spec == *spec))
        .find_map(Running::error)
}

#[derive(Debug, Clone, Copy)]
struct Source {
    /// Index into the running effects.
    effect: usize,
    at: (f32, f32),
    span: Span,
}

/// Where each LED of one device gets its colour; `None` = main effect.
pub struct Plan(Vec<Option<Source>>);

impl Plan {
    pub fn new(
        device: &DeviceEffects,
        running: &[Running],
        layout: &LedLayout,
        region: Region,
        orientation: Orientation,
    ) -> Self {
        let mut leds = vec![None; layout.len()];
        let find = |spec: &EffectSpec| running.iter().position(|r| r.spec == *spec);
        let on_canvas = |index: usize| {
            let (x, y) = layout.normalized_pos(index).unwrap_or((0.0, 0.0));
            let (x, y) = orientation.apply(x, y);
            (region.x + x * region.w, region.y + y * region.h)
        };
        if let Some(effect) = device.effect.as_ref().and_then(find) {
            for (index, led) in leds.iter_mut().enumerate() {
                let at = match device.span {
                    Span::Canvas => on_canvas(index),
                    Span::Target => {
                        let (x, y) = layout.normalized_pos(index).unwrap_or((0.0, 0.0));
                        orientation.apply(x, y)
                    }
                };
                *led = Some(Source {
                    effect,
                    at,
                    span: device.span,
                });
            }
        }
        for zone in &device.zones {
            let Some(effect) = find(&zone.effect) else {
                continue;
            };
            // The layout may have shrunk since the zone was saved.
            let members = zone
                .leds
                .iter()
                .map(|l| usize::from(*l))
                .filter(|l| *l < layout.len());
            let cells = || members.clone().map(|l| layout.leds[l].pos);
            let bounds = |axis: fn((u16, u16)) -> u16| {
                let low = cells().map(axis).min().unwrap_or(0);
                let high = cells().map(axis).max().unwrap_or(0);
                (f32::from(low), f32::from(high - low) + 1.0)
            };
            let ((left, width), (top, height)) = (bounds(|p| p.0), bounds(|p| p.1));
            for index in members.clone() {
                let at = match zone.span {
                    Span::Canvas => on_canvas(index),
                    Span::Target => {
                        let (x, y) = layout.leds[index].pos;
                        orientation.apply(
                            (f32::from(x) - left + 0.5) / width,
                            (f32::from(y) - top + 0.5) / height,
                        )
                    }
                };
                leds[index] = Some(Source {
                    effect,
                    at,
                    span: zone.span,
                });
            }
        }
        Self(leds)
    }

    pub fn uses(&self, effect: usize) -> bool {
        self.0.iter().flatten().any(|s| s.effect == effect)
    }

    pub fn positions(&self, effect: usize) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.0
            .iter()
            .flatten()
            .filter(move |s| s.effect == effect)
            .map(|s| s.at)
    }

    /// Overwrites the main effect's colours in `frame`. LEDs whose effect
    /// failed keep them.
    pub fn apply(&self, running: &[Running], frame: &mut Frame) {
        let failed: Vec<bool> = running.iter().map(|r| r.error().is_some()).collect();
        for (color, source) in frame.colors_mut().iter_mut().zip(&self.0) {
            if let Some(s) = source.filter(|s| !failed[s.effect]) {
                *color = running[s.effect].canvas.sample(s.at.0, s.at.1);
            }
        }
    }

    /// Colour at a canvas position for a LED that is placed separately from its
    /// device; `None` when its effect does not follow the canvas.
    pub fn sample(
        &self,
        led: usize,
        x: f32,
        y: f32,
        running: &[Running],
        main: &Canvas,
    ) -> Option<Rgb> {
        match self.0.get(led).copied().flatten() {
            Some(s) if running[s.effect].error().is_none() => match s.span {
                Span::Canvas => Some(running[s.effect].canvas.sample(x, y)),
                Span::Target => None,
            },
            _ => Some(main.sample(x, y)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freergb_core::Led;

    fn named(names: &[&str]) -> LedLayout {
        let mut layout = LedLayout::strip(names.len() as u16);
        layout.leds = names
            .iter()
            .enumerate()
            .map(|(i, name)| Led {
                name: (*name).into(),
                pos: (i as u16, 0),
            })
            .collect();
        layout
    }

    fn solid(color: Rgb) -> Option<EffectSpec> {
        Some(EffectSpec::Solid { color })
    }

    fn zone(name: &str, leds: Option<Vec<u16>>, effect: Option<EffectSpec>) -> Change {
        Change {
            id: "d".into(),
            zone: Some(name.into()),
            leds,
            effect,
            span: Span::Target,
        }
    }

    #[test]
    fn zones_come_from_led_names_only_when_they_make_sense() {
        let zones = suggest_zones(&named(&[
            "Fan 1 LED 1",
            "Fan 1 LED 2",
            "Fan 2 LED 1",
            "Strip: LED 1",
            "Logo LED",
        ]));
        let names: Vec<_> = zones.iter().map(|z| z.name.as_str()).collect();
        assert_eq!(names, ["Fan 1", "Fan 2", "Strip", "Logo"]);
        assert_eq!(zones[0].leds, [0, 1]);
        assert!(suggest_zones(&LedLayout::strip(8)).is_empty());
        let keys: Vec<String> = ('A'..='Z').map(|c| format!("Key {c}")).collect();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        assert!(suggest_zones(&named(&keys)).is_empty());
    }

    #[test]
    fn changes_are_validated_and_empty_devices_disappear() {
        let layout = named(&["Fan 1 LED 1", "Fan 1 LED 2", "Fan 2 LED 1"]);
        let none = Assignments::new();
        let one = changed(&none, zone("Fan 1", None, solid(Rgb::RED)), &layout).unwrap();
        assert_eq!(one["d"].zones[0].leds, [0, 1], "suggested zone");
        assert!(matches!(
            changed(&none, zone("Mine", None, solid(Rgb::RED)), &layout),
            Err(SetError::NotFound(_))
        ));
        for leds in [vec![], vec![3], vec![1, 2]] {
            assert!(
                matches!(
                    changed(
                        &one,
                        zone("Mine", Some(leds.clone()), solid(Rgb::RED)),
                        &layout
                    ),
                    Err(SetError::Invalid(_))
                ),
                "{leds:?}: empty, missing or already taken"
            );
        }
        // A new colour keeps the LEDs; removing the last effect leaves nothing.
        let two = changed(&one, zone("Fan 1", None, solid(Rgb::BLUE)), &layout).unwrap();
        assert_eq!(two["d"].zones.len(), 1);
        assert_eq!(two["d"].zones[0].leds, [0, 1]);
        assert!(changed(&two, zone("Fan 1", None, None), &layout)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn limits_count_different_effects_only() {
        let color = |n: u8| EffectSpec::Solid {
            color: Rgb::new(n, 0, 0),
        };
        let package = |n: u8| EffectSpec::Marketplace {
            id: format!("fx{n}"),
            version: "1.0.0".into(),
            parameters: Default::default(),
        };
        let all = |count: u8, spec: &dyn Fn(u8) -> EffectSpec| -> Assignments {
            (0..count)
                .map(|n| {
                    let device = DeviceEffects {
                        effect: Some(spec(n)),
                        ..Default::default()
                    };
                    (format!("d{n}"), device)
                })
                .collect()
        };
        assert!(validate(&all(100, &|_| color(1))).is_ok());
        assert!(validate(&all(64, &color)).is_ok());
        assert!(validate(&all(65, &color)).is_err());
        assert!(validate(&all(4, &package)).is_ok());
        assert!(validate(&all(5, &package)).is_err());
    }
}
