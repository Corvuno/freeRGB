//! Effects of single devices and zones, as the service reports them in
//! `devices.list`. The most specific one wins: zone, device, main effect.

use freergb_effects::EffectSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// What an effect is stretched over: the device or zone itself, or the canvas
/// that all devices share.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    #[default]
    Target,
    Canvas,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Zone {
    pub name: String,
    pub leds: Vec<u16>,
    pub effect: EffectSpec,
    #[serde(default)]
    pub span: Span,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Own {
    #[serde(default)]
    pub effect: Option<EffectSpec>,
    #[serde(default)]
    pub span: Span,
    #[serde(default)]
    pub zones: Vec<Zone>,
}

/// By device id; devices that follow the main effect are absent.
pub type Owns = BTreeMap<String, Own>;

/// A zone the user can pick, with its LEDs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ZoneLeds {
    pub name: String,
    pub leds: Vec<u16>,
}

/// The device, or the zone of it, that the page edits.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub device: String,
    pub zone: Option<ZoneLeds>,
}

pub fn from_devices(devices: &Value) -> Owns {
    devices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let own = serde_json::from_value(d.get("effects")?.clone()).ok()?;
            Some((d["info"]["id"].as_str()?.to_owned(), own))
        })
        .collect()
}

/// Every effect in use besides the main one.
pub fn specs(owns: &Owns) -> impl Iterator<Item = &EffectSpec> {
    owns.values()
        .flat_map(|o| o.effect.iter().chain(o.zones.iter().map(|z| &z.effect)))
}

/// The effect `target` shows, its span, and whether it is the target's own.
pub fn shown(owns: &Owns, main: &EffectSpec, target: Option<&Target>) -> (EffectSpec, Span, bool) {
    let follows = || (main.clone(), Span::Canvas, false);
    let Some(target) = target else {
        return follows();
    };
    let Some(own) = owns.get(&target.device) else {
        return follows();
    };
    if let Some(wanted) = &target.zone {
        if let Some(zone) = own.zones.iter().find(|z| z.name == wanted.name) {
            return (zone.effect.clone(), zone.span, true);
        }
    }
    match &own.effect {
        Some(effect) => (effect.clone(), own.span, target.zone.is_none()),
        None => follows(),
    }
}

/// Gives `target` an effect of its own, or takes it away.
pub fn assign(owns: &mut Owns, target: &Target, effect: Option<EffectSpec>, span: Span) {
    let own = owns.entry(target.device.clone()).or_default();
    match &target.zone {
        None => {
            own.span = span;
            own.effect = effect;
        }
        Some(zone) => {
            let known = own.zones.iter().position(|z| z.name == zone.name);
            match (effect, known) {
                (Some(effect), Some(i)) => {
                    own.zones[i].effect = effect;
                    own.zones[i].span = span;
                }
                (Some(effect), None) => own.zones.push(Zone {
                    name: zone.name.clone(),
                    leds: zone.leds.clone(),
                    effect,
                    span,
                }),
                (None, Some(i)) => {
                    own.zones.remove(i);
                }
                (None, None) => {}
            }
        }
    }
    if own.effect.is_none() && own.zones.is_empty() {
        owns.remove(&target.device);
    }
}

/// Zones to choose from: those in use, then the suggested ones that are free.
/// A LED belongs to one zone only, so overlapping suggestions are left out.
pub fn zones(own: Option<&Own>, suggested: &[ZoneLeds]) -> Vec<ZoneLeds> {
    let mut all: Vec<ZoneLeds> = own
        .into_iter()
        .flat_map(|o| &o.zones)
        .map(|z| ZoneLeds {
            name: z.name.clone(),
            leds: z.leds.clone(),
        })
        .collect();
    let used = all.clone();
    all.extend(
        suggested
            .iter()
            .filter(|s| {
                used.iter()
                    .all(|u| u.name != s.name && !u.leds.iter().any(|l| s.leds.contains(l)))
            })
            .cloned(),
    );
    all.sort_by_key(|z| z.leds.iter().min().copied());
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(name: &str) -> EffectSpec {
        EffectSpec::default_for(name).unwrap()
    }

    fn target(zone: Option<&str>) -> Target {
        Target {
            device: "a".into(),
            zone: zone.map(|name| ZoneLeds {
                name: name.into(),
                leds: vec![0, 1],
            }),
        }
    }

    #[test]
    fn the_most_specific_effect_wins_and_removal_falls_back() {
        let main = spec("rainbow_wave");
        let mut owns = Owns::new();
        let (device, zone) = (target(None), target(Some("Fan 1")));
        assert_eq!(
            shown(&owns, &main, Some(&zone)),
            (main.clone(), Span::Canvas, false)
        );
        assign(&mut owns, &device, Some(spec("solid")), Span::Target);
        assert_eq!(
            shown(&owns, &main, Some(&zone)),
            (spec("solid"), Span::Target, false)
        );
        assign(&mut owns, &zone, Some(spec("breathing")), Span::Canvas);
        assert_eq!(
            shown(&owns, &main, Some(&zone)),
            (spec("breathing"), Span::Canvas, true)
        );
        assert_eq!(shown(&owns, &main, Some(&device)).0, spec("solid"));
        assert_eq!(shown(&owns, &main, None).0, main);
        assert_eq!(specs(&owns).count(), 2);
        assign(&mut owns, &zone, None, Span::Target);
        assign(&mut owns, &device, None, Span::Target);
        assert!(owns.is_empty(), "a device without its own effect is absent");
    }

    #[test]
    fn effects_are_read_from_the_device_list() {
        let list = json!([
            {"info": {"id": "a"}, "effects": {"effect": null, "span": "target", "zones": [
                {"name": "Fan 1", "leds": [0, 1], "effect": spec("solid"), "span": "canvas"}]}},
            {"info": {"id": "b"}}
        ]);
        let owns = from_devices(&list);
        assert_eq!(owns.len(), 1);
        assert_eq!(owns["a"].zones[0].span, Span::Canvas);
    }

    #[test]
    fn suggestions_that_overlap_a_used_zone_are_left_out() {
        let mut owns = Owns::new();
        assign(
            &mut owns,
            &target(Some("Mine")),
            Some(spec("solid")),
            Span::Target,
        );
        let free = |name: &str, leds: &[u16]| ZoneLeds {
            name: name.into(),
            leds: leds.to_vec(),
        };
        let all = zones(
            owns.get("a"),
            &[free("Fan 1", &[1, 2]), free("Fan 2", &[3, 4])],
        );
        let names: Vec<_> = all.iter().map(|z| z.name.as_str()).collect();
        assert_eq!(names, ["Mine", "Fan 2"]);
    }
}
