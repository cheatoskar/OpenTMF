//! Settings of cubes, towers and gravity in the panel.

use std::ops::RangeInclusive;

use egui::Ui;
use tmf_modes::objects::{CUBE_SIZES, GRAVITIES, TILTS, TOWER_ANGLES, TOWER_RANGES, TOWER_STRENGTHS};
use tmf_modes::portals::{AREA_SIZES, Look};
use tmf_modes::towers::BRAKES;
use tmf_place::{Sizes, Tool};

use crate::panel::Kit;

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Place|Edge", "Kante"),
    ("|Place|With a cube", "Mit Würfel"),
    ("|Place|Empty field", "Leeres Feld"),
    ("An empty field takes a cube that comes through a portal.", "Ein leeres Feld nimmt einen Würfel auf, der durch ein Portal kommt."),
    ("A cube goes back when the car that pushed it last goes back: to the checkpoint or to the start.", "Ein Würfel geht mit dem Auto zurück, das ihn zuletzt geschoben hat: auf den Stand am Checkpoint oder am Start."),
    ("|Place|Range", "Reichweite"),
    ("|Place|Angle of view", "Sichtwinkel"),
    ("|Place|Strength", "Stärke"),
    ("|Place|Pushes", "Stößt"),
    ("|Place|Slows", "Bremst"),
    ("|Place|Always on", "Immer an"),
    ("|Place|Off by channel", "Aus per Kanal"),
    ("|Place|Zone", "Bereich"),
    ("|Place|Pale plates", "Helle Platten"),
    ("|Place|Unobtrusive", "Unauffällig"),
    ("|Place|Dark plates", "Dunkle Platten"),
    ("|Place|Depth", "Tiefe"),
    ("|Place|Portals are allowed", "Portale sind erlaubt"),
    ("|Place|Everywhere", "Überall"),
    ("|Place|On blocks", "Auf Blöcken"),
    ("|Place|On portal surfaces", "Auf Portalflächen"),
    ("|Place|Rectangle", "Rechteck"),
    ("|Place|One block", "Ein Block"),
    ("There is no block here.", "Hier ist kein Block."),
    ("|Place|All of its kind", "Alle dieser Art"),
    ("Click a block to allow portals on it, click it again to forbid them. Blocks that are built later are not included.", "Klick auf einen Block erlaubt dort Portale, ein zweiter Klick verbietet sie wieder. Später gebaute Blöcke sind nicht dabei."),
    ("|Place|Whole track", "Ganze Strecke"),
    ("|Place|Times the usual", "Mal so stark"),
    ("|Place|Tilt", "Neigung"),
    ("0 is down, 90 the direction it looks, 180 up.", "0 ist nach unten, 90 in Blickrichtung, 180 nach oben."),
];

pub fn options(kit: &mut Kit, ui: &mut Ui, tool: Tool, s: &mut Sizes, picked: bool) {
    let number = |kit: &mut Kit, ui: &mut Ui, msgid: &str, v: &mut f32, range: RangeInclusive<f32>, speed: f32, unit: &str| {
        ui.horizontal(|ui| {
            kit.hint(ui, msgid);
            crate::panel::number(ui, v, f64::from(speed) * 2.0, range, |d| d.speed(speed).max_decimals(2).suffix(unit));
        });
    };
    match tool {
        Tool::Cube => {
            number(kit, ui, "|Place|Edge", &mut s.cube, CUBE_SIZES, 0.02, " m");
            if let Some(i) = kit.row(ui, &["|Place|With a cube", "|Place|Empty field"], |i| (i == 0) == s.there) {
                s.there = i == 0;
            }
            kit.hint(ui, if s.there { "A cube goes back when the car that pushed it last goes back: to the checkpoint or to the start." } else { "An empty field takes a cube that comes through a portal." });
        }
        Tool::Tower => {
            number(kit, ui, "|Place|Range", &mut s.range, TOWER_RANGES, 0.5, " m");
            number(kit, ui, "|Place|Angle of view", &mut s.angle, TOWER_ANGLES, 1.0, "°");
            // What the car feels; the file keeps the strength.
            let times = if s.slows { BRAKES } else { 1.0 };
            let was = s.strength * times;
            let mut feels = was;
            number(kit, ui, "|Place|Strength", &mut feels, TOWER_STRENGTHS.start() * times..=TOWER_STRENGTHS.end() * times, 0.2, " m/s");
            if feels != was {
                s.strength = (feels / times).clamp(*TOWER_STRENGTHS.start(), *TOWER_STRENGTHS.end());
            }
            if let Some(i) = kit.row(ui, &["|Place|Pushes", "|Place|Slows"], |i| (i == 1) == s.slows) {
                s.slows = i == 1;
            }
            if let Some(i) = kit.row(ui, &["|Place|Always on", "|Place|Off by channel"], |i| (i == 1) == s.stops) {
                s.stops = i == 1;
            }
        }
        Tool::Gravity => {
            if let Some(i) = kit.row(ui, &["|Place|Zone", "|Place|Whole track"], |i| (i == 1) == s.whole) {
                s.whole = i == 1;
            }
            if !s.whole {
                number(kit, ui, "|Place|Height", &mut s.high, 1.0..=200.0, 0.2, " m");
            }
            number(kit, ui, "|Place|Times the usual", &mut s.pull, GRAVITIES, 0.01, "");
            number(kit, ui, "|Place|Tilt", &mut s.tilt, TILTS, 1.0, "°");
            kit.hint(ui, "0 is down, 90 the direction it looks, 180 up.");
        }
        Tool::Surface => {
            if let Some(i) = kit.row(ui, &["|Place|Pale plates", "|Place|Unobtrusive", "|Place|Dark plates"], |i| Look::ALL[i] == s.look) {
                s.look = Look::ALL[i];
            }
            if picked {
                for (name, v) in ["|Place|Width", "|Place|Depth", "|Place|Height"].into_iter().zip(&mut s.area) {
                    number(kit, ui, name, v, AREA_SIZES, 0.1, " m");
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        crate::panel::add_texts(&mut c, "de");
        let code = include_str!("device_panel.rs").split("#[cfg(test)]").next().unwrap_or("");
        for id in code.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| l.split('"').skip(1).step_by(2)) {
            let words = id.starts_with(|c: char| c.is_ascii_alphanumeric()) && id.contains(' ') && id.is_ascii();
            if id.starts_with('|') || words {
                assert!(c.knows(id) || GERMAN.iter().any(|g| g.1 == id), "{id}");
            }
        }
    }
}
