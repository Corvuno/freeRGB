//! Names and descriptions of the project's own catalogue effects. The signed
//! catalogue holds one language per effect, German for most of them; this gives
//! German users German texts and everyone else English ones.

use crate::i18n;
use serde_json::Value;

/// Publisher id of the effects below.
const PUBLISHER: &str = "leotrax3d";

/// Id, English name and description, German name and description.
const TEXTS: [[&str; 5]; 32] = [
    ["aurora", "Aurora", "Flowing teal and violet curtains.", "Aurora", "Fließende Vorhänge in Türkis und Violett."],
    ["comet", "Comet", "A warm comet crossing all devices.", "Komet", "Ein warmer Komet zieht über alle Geräte."],
    ["prism", "Prism", "A vivid field of shifting colour.", "Prisma", "Eine lebhafte Fläche aus wandernden Farben."],
    ["polarlicht", "Northern lights", "Soft bands of colour drifting in layers.", "Polarlicht", "Mehrschichtige weich wandernde Farbbänder."],
    ["feuer", "Fire", "Flickering flames above a bed of embers.", "Feuer", "Flackernde Flammen über einer Glutzone."],
    ["gewitter", "Thunderstorm", "Irregular lightning with afterglow on a dark background.", "Gewitter", "Unregelmäßige Blitze mit Nachleuchten über dunklem Hintergrund."],
    ["regentropfen", "Raindrops", "Drops that send out spreading rings.", "Regentropfen", "Tropfen erzeugen sich ausbreitende Kreiswellen."],
    ["sternenhimmel", "Starry sky", "Stars that each shine and fade in their own time.", "Sternenhimmel", "Sterne mit unabhängiger Helligkeit und Lebensdauer."],
    ["meteorschauer", "Meteor shower", "Staggered meteors with directed tails.", "Meteorschauer", "Versetzte Meteore mit gerichteten Schweifen."],
    ["ozean", "Ocean", "Overlapping deep waves with bright crests of foam.", "Ozean", "Überlagerte Tiefenwellen mit hellen Schaumkronen."],
    ["lava", "Lava", "Hot patches of colour that slowly flow and merge.", "Lava", "Langsam fließende verschmelzende heiße Farbflächen."],
    ["plasma", "Plasma", "Mathematical waves of colour running into each other.", "Plasma", "Ineinanderlaufende mathematische Farbwellen."],
    ["galaxie", "Galaxy", "Rotating spiral arms with twinkling stars.", "Galaxie", "Rotierende Spiralarme mit unabhängig funkelnden Sternen."],
    ["schwarzes-loch", "Black hole", "A spiral pull around a dark core with an outer ring.", "Schwarzes Loch", "Spiralförmiger Sog um einen dunklen Kern mit Außenring."],
    ["konfetti", "Confetti", "Colourful particles that appear and fade independently.", "Konfetti", "Bunte Partikel mit unabhängigen Geburtszeiten und Verblassen."],
    ["gluehwuermchen", "Fireflies", "Slowly wandering, pulsing points of light.", "Glühwürmchen", "Langsam wandernde pulsierende Lichtpunkte."],
    ["neonroehren", "Neon tubes", "Segmented tubes that flicker on one after another.", "Neonröhren", "Segmentierte Röhren mit zeitversetztem Startflackern."],
    ["cyberpunk", "Cyberpunk", "Hard blocks of colour with running lights and rare glitches.", "Cyberpunk", "Harte Farbflächen mit Lauflichtern und seltenen Störungen."],
    ["matrixregen", "Matrix rain", "Falling trails of light of varying length.", "Matrixregen", "Fallende Lichtspuren mit wechselnder Länge."],
    ["radar", "Radar", "A rotating beam lights up targets that keep glowing.", "Radar", "Rotierender Suchstrahl erhellt nachleuchtende Ziele."],
    ["herzschlag", "Heartbeat", "A rhythmic double pulse with an adjustable pause.", "Herzschlag", "Rhythmischer Doppelpuls mit einstellbarer Ruhephase."],
    ["atemlicht", "Breathing light", "A soft brightness curve with an optional colour change.", "Atemlicht", "Weiche Helligkeitskurve mit optionalem Farbwechsel."],
    ["pendel", "Pendulum", "A point of light swings with soft turning points.", "Pendel", "Ein Lichtpunkt schwingt mit weichen Umkehrpunkten."],
    ["kaleidoskop", "Kaleidoscope", "Rotating colour patterns with adjustable symmetry.", "Kaleidoskop", "Rotierende Farbmuster mit einstellbarer Spiegelsymmetrie."],
    ["schachbrett", "Chessboard", "Moving, alternating squares that blend into each other.", "Schachbrett", "Wandernde wechselnde Felder mit Überblendung."],
    ["farbfluss", "Colour flow", "Several palette colours flow in a direction you choose.", "Farbfluss", "Mehrere Palettenfarben fließen entlang einer wählbaren Richtung."],
    ["feuerwerk", "Fireworks", "Rising rockets burst into fading sparks.", "Feuerwerk", "Aufsteigende Raketen zerfallen in ausglühende Funken."],
    ["reaktionsdiffusion", "Reaction diffusion", "Two reacting, spreading substances form organic patterns.", "Reaktionsdiffusion", "Zwei reagierende diffundierende Stoffe bilden organische Muster."],
    ["klangbild", "Sound picture", "Bars follow the music, and the bass lights up the background.", "Klangbild", "Balken folgen der Musik, der Bass lässt den Hintergrund leuchten."],
    ["bildfluss", "Picture flow", "Soft colours of the screen with slowly drifting light.", "Bildfluss", "Weiche Farben des Bildschirms mit langsam wanderndem Licht."],
    ["temperaturlicht", "Temperature light", "Blue for cool, red for hot hardware. Source: 0 processor, 1 graphics card, 2 coolant, 3 drives.", "Temperaturlicht", "Blau bei kühler, rot bei heißer Hardware. Quelle: 0 Prozessor, 1 Grafikkarte, 2 Kühlflüssigkeit, 3 Laufwerke."],
    ["poison", "Poison", "Layers of purple smoke, light and dark, with two more colours and ripples flowing through.", "Poison", "Schichten aus violettem Rauch, hell und dunkel, durchzogen von zwei weiteren Farben und Wellenringen."],
];

/// Name and description of a package in the user's language, as far as known.
pub fn of(package: &Value) -> (&str, &str) {
    let text = |key: &str| package[key].as_str().unwrap_or_default();
    let id = text("id");
    if package["publisher"]["id"] == PUBLISHER {
        if let Some([_, name, description, name_de, description_de]) =
            TEXTS.iter().find(|row| row[0] == id)
        {
            return if i18n::is_german() {
                (name_de, description_de)
            } else {
                (name, description)
            };
        }
    }
    let name = text("name");
    (if name.is_empty() { id } else { name }, text("description"))
}

/// The category in the user's language, or as the publisher wrote it.
pub fn category(package: &Value) -> String {
    let written = package["category"].as_str().unwrap_or_default();
    // The first reactive effects were published with the German word.
    let key = match written.to_lowercase().as_str() {
        "reaktiv" => "market.category.reactive".to_owned(),
        other => format!("market.category.{other}"),
    };
    let known = i18n::t(&key);
    if known == key {
        written.to_owned()
    } else {
        known
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Vec<Value> {
        let all: Value =
            serde_json::from_str(include_str!("../../../effects/catalog.json")).unwrap();
        all["effects"].as_array().unwrap().clone()
    }

    #[test]
    fn every_own_effect_has_both_languages() {
        i18n::set_language(Some("de"));
        let german: Vec<_> = catalog().iter().map(|p| of(p).1.to_owned()).collect();
        assert_eq!(category(&json!({"category": "Reaktiv"})), "Reaktiv");
        i18n::set_language(Some("fr"));
        for (package, german) in catalog().iter().zip(german) {
            assert_ne!(of(package).1, german, "{}", package["id"]);
        }
        i18n::set_language(Some("en"));
        for package in catalog() {
            assert!(i18n::t(&format!(
                "market.category.{}",
                category(&package).to_lowercase()
            ))
            .starts_with(char::is_uppercase));
        }
    }

    #[test]
    fn effects_of_others_keep_their_own_words() {
        let other = json!({
            "id": "aurora", "name": "Mine", "description": "Text", "category": "Odd",
            "publisher": {"id": "someone"},
        });
        assert_eq!(of(&other), ("Mine", "Text"));
        assert_eq!(category(&other), "Odd");
        assert_eq!(of(&json!({"id": "x"})), ("x", ""));
    }
}
