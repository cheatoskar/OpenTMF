//! Making a track out of a model: first settings, what lies under the pointer, and rules from clicked faces.

use glam::Vec3;

use crate::mesh::Placing;
use crate::model::{Model, Part};
use crate::settings::{Draft, Gate, Place, Rule, Settings, Target};
use crate::surface::{Sides, Surface, Treatment, guess};

const fn up(id: u8) -> Treatment {
    Treatment { surface: Some(Surface(id)), sides: Sides::Up, visible: true, sink_mm: 0 }
}

/// What a clicked face can become: word for the list, treatment, linear colour in the surface view.
pub const KINDS: &[(&str, Treatment, [f32; 3])] = &[
    ("Road", up(16), [0.10, 0.10, 0.12]),
    ("Concrete", up(0), [0.35, 0.35, 0.33]),
    ("Dirt", up(6), [0.22, 0.10, 0.04]),
    ("Grass", up(2), [0.05, 0.25, 0.04]),
    ("Sand", up(5), [0.55, 0.42, 0.18]),
    ("Snow", up(21), [0.80, 0.85, 0.90]),
    ("Ice", up(3), [0.25, 0.60, 0.80]),
    ("Turbo", up(7), [0.90, 0.55, 0.02]),
    ("Wall", Treatment { surface: Some(Surface::CONCRETE), sides: Sides::Both, visible: true, sink_mm: 0 }, [0.55, 0.06, 0.05]),
    ("Scenery", Treatment::SCENERY, [0.20, 0.12, 0.35]),
];

/// The entry of [`KINDS`] a treatment belongs to: walls by their two sides, the rest by surface.
pub fn kind(t: Treatment) -> Option<usize> {
    let same = |k: &Treatment| k.surface == t.surface && (k.surface != Some(Surface::CONCRETE) || (k.sides == Sides::Both) == (t.sides == Sides::Both));
    KINDS.iter().position(|(_, k, _)| same(k))
}

pub fn colour(t: Treatment) -> [f32; 3] {
    kind(t).map_or([0.30, 0.25, 0.20], |k| KINDS[k].2)
}

/// Size a model gets that is clearly not in metres (draft: a lap of a few kilometres fits on it).
const USUAL_SIZE_M: f32 = 1000.0;

/// Settings for a freshly imported model: size by guess, middle at the origin, lowest point at height 0.
pub fn first_settings(model: &Model, name: &str, credit: Option<String>) -> Draft {
    let mut d = Settings::parse_draft("").unwrap_or_else(|_| unreachable!("an empty draft is valid"));
    d.settings.name = crate::settings::value_text(name, 60);
    d.settings.credit = credit;
    if let Some((lo, hi)) = bounds(model) {
        let size = (hi - lo).max_element();
        if size > 0.0 && !(200.0..=6000.0).contains(&size) {
            // One leading digit: a number the player can read and change.
            let s = USUAL_SIZE_M / size;
            let step = 10f32.powf(s.log10().floor());
            d.settings.scale = ((s / step).round() * step).clamp(1e-6, 1e6);
        }
    }
    centre(model, &mut d.settings);
    d
}

/// Puts the middle of the model at the origin and its lowest point at height 0, for the scale and turn set now.
pub fn centre(model: &Model, s: &mut Settings) {
    s.offset = [0.0; 3];
    let placing = Placing::of(s);
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for p in model.parts.iter().flat_map(|p| &p.positions).map(|p| placing.point(*p)).filter(|p| p.is_finite()) {
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let o = Vec3::new(-(lo.x + hi.x) * 0.5, -lo.y, -(lo.z + hi.z) * 0.5);
    if o.is_finite() && o.abs().max_element() <= 1e6 {
        s.offset = o.to_array();
    }
}

fn bounds(model: &Model) -> Option<(Vec3, Vec3)> {
    let points = model.parts.iter().flat_map(|p| &p.positions).map(|p| Vec3::from_array(*p)).filter(|p| p.is_finite());
    points.fold(None, |b: Option<(Vec3, Vec3)>, p| Some(b.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p)))))
}

pub fn treatment(settings: &Settings, model: &Model, part: &Part) -> Treatment {
    let material = model.materials.get(part.material).map_or("", |m| m.name.as_str());
    settings.treatment(material, &part.node, &part.mesh).or_else(|| guess(material)).unwrap_or(Treatment::solid(Surface::CONCRETE))
}

/// Every face as it stands on the track, with the number of its part. `solid_only`: without what cars drive through.
pub fn faces<'a>(model: &'a Model, settings: &'a Settings, solid_only: bool) -> impl Iterator<Item = ([Vec3; 3], u32)> + 'a {
    let placing = Placing::of(settings);
    let parts = model.parts.iter().enumerate().map(move |(i, p)| (i, p, treatment(settings, model, p)));
    parts.filter(move |(_, _, t)| if solid_only { t.surface.is_some() } else { t.visible }).flat_map(move |(i, p, t)| {
        let sink = Vec3::Y * (f32::from(t.sink_mm) / 1000.0);
        p.triangles.iter().map(move |t| (t.map(|v| placing.point(p.positions[v as usize]) - sink), i as u32))
    })
}

/// Which faces a click on a part changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// All that share its material.
    Material,
    /// Only the object, for models that paint road and walls with one material.
    Object,
}

/// `name` as a pattern that matches it: signs with a meaning in the file or in patterns stand for any one.
fn pattern(name: &str) -> String {
    let n = name.chars().count();
    let sign = |(i, c): (usize, char)| {
        let edge = i == 0 || i + 1 == n;
        if c.is_control() || matches!(c, '*' | '#' | '=' | '"') || edge && c.is_whitespace() { '?' } else { c }
    };
    name.chars().enumerate().map(sign).collect()
}

/// A rule for the clicked part, in front of all that would win over it. An existing sink of the same faces stays.
pub fn set_treatment(settings: &mut Settings, model: &Model, part: usize, reach: Reach, to: Treatment) -> Result<(), String> {
    let part = model.parts.get(part).ok_or("no such part")?;
    let old = treatment(settings, model, part);
    let to = Treatment { sink_mm: if to.surface.is_some() { old.sink_mm } else { 0 }, ..to };
    let (target, name) = match reach {
        Reach::Material => (Target::Material, model.materials.get(part.material).map_or("", |m| m.name.as_str())),
        Reach::Object => (Target::Object, if part.node.is_empty() { part.mesh.as_str() } else { part.node.as_str() }),
    };
    let rule = Rule { target, pattern: pattern(name), treatment: to };
    let mut rules = settings.rules.clone();
    rules.retain(|r| r.target != rule.target || r.pattern != rule.pattern);
    if rules.len() >= crate::settings::MAX_RULES {
        return Err("too many rules in this track".into());
    }
    // Objects before materials: what was chosen for one object survives a click on its material.
    let at = if target == Target::Object { 0 } else { rules.iter().take_while(|r| r.target == Target::Object).count() };
    rules.insert(at, rule.clone());
    settings.rules = rules;
    if treatment(settings, model, part) != to {
        settings.rules.remove(at);
        settings.rules.insert(0, rule);
    }
    Ok(())
}

/// The track with its start at `from`, for a drive while it is still being built: what is missing for a race is left out,
/// and a missing finish is out of reach.
pub fn trial(draft: Draft, from: Place) -> Settings {
    let Draft { mut settings, finish, .. } = draft;
    // One car, and it starts here.
    loop {
        let grid = settings.modes.objects.iter().position(|o| matches!(o, tmf_modes::objects::Object::Grid { .. }));
        let Some(i) = grid else { break };
        settings.modes.objects.remove(i);
    }
    settings.start = from;
    if settings.checkpoints.is_empty() {
        settings.laps = 1;
    }
    let here = from.above(0.5);
    let usable = finish.filter(|f| !settings.checkpoints.is_empty() || f.crossing(here, here).is_none());
    settings.finish = usable.unwrap_or(Gate { place: Place { ground: from.above(5000.0), heading_deg: 0.0 }, width: 1.0, height: 1.0, depth: 1.0 });
    settings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelMaterial;

    fn part(node: &str, material: usize) -> Part {
        Part {
            node: node.into(),
            material,
            positions: vec![[1.0, 2.0, 1.0], [1.0, 2.0, 5.0], [3.0, 3.0, 1.0]],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        }
    }

    fn model() -> Model {
        let materials = ["atlas", "", " Odd #1=\"*\n"].map(ModelMaterial::named).to_vec();
        Model { materials, parts: vec![part("Road_1", 0), part("Fence", 0), part("", 1), part("x", 2)], ..Default::default() }
    }

    #[test]
    fn a_small_model_grows_and_stands_in_the_middle() {
        let m = model();
        let d = first_settings(&m, "My # track\n", None);
        assert_eq!((d.settings.name.as_str(), d.settings.scale), ("My   track", 300.0));
        let points: Vec<Vec3> = faces(&m, &d.settings, false).flat_map(|(t, _)| t).collect();
        let lo = points.iter().fold(Vec3::INFINITY, |a, b| a.min(*b));
        let hi = points.iter().fold(Vec3::NEG_INFINITY, |a, b| a.max(*b));
        assert!(lo.y.abs() < 1e-2 && ((lo + hi) * 0.5 * Vec3::new(1.0, 0.0, 1.0)).length() < 1e-2);
        assert_eq!(faces(&m, &d.settings, false).map(|f| f.1).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }

    #[test]
    fn a_click_changes_the_material_or_the_object() {
        let (m, mut s) = (model(), first_settings(&model(), "", None).settings);
        let now = |s: &Settings, i: usize| kind(treatment(s, &m, &m.parts[i])).map(|k| KINDS[k].0);
        set_treatment(&mut s, &m, 0, Reach::Material, KINDS[0].1).unwrap();
        assert_eq!((now(&s, 0), now(&s, 1)), (Some("Road"), Some("Road")));
        set_treatment(&mut s, &m, 1, Reach::Object, KINDS[8].1).unwrap();
        assert_eq!((now(&s, 0), now(&s, 1)), (Some("Road"), Some("Wall")));
        set_treatment(&mut s, &m, 0, Reach::Material, KINDS[3].1).unwrap();
        assert_eq!((now(&s, 0), now(&s, 1), s.rules.len()), (Some("Grass"), Some("Wall"), 2));
        // Clicking the fence and asking for its material: what was clicked must change.
        set_treatment(&mut s, &m, 1, Reach::Material, KINDS[4].1).unwrap();
        assert_eq!((now(&s, 1), s.rules.len()), (Some("Sand"), 2));
        assert_eq!(faces(&m, &s, true).count(), 4);
    }

    #[test]
    fn a_trial_starts_anywhere() {
        let here = Place { ground: [1.0, 2.0, 3.0], heading_deg: 45.0 };
        let parse = |t: &str| Settings::parse_draft(t).unwrap();
        for (text, laps, far) in [
            ("laps = 3\ngrid 9 9 9 0\ngrid 8 9 9 0\nitembox 5 5 5", 1, true),
            ("finish = 1 2 3 0", 1, true),
            ("finish = 100 2 3 0", 1, false),
            ("laps = 3\ncheckpoint = 50 2 3 0\nfinish = 1 2 3 0", 3, false),
        ] {
            let s = trial(parse(text), here);
            assert_eq!((s.start, s.laps, s.finish.place.ground[1] > 1000.0), (here, laps, far), "{text}");
            assert_eq!(s.modes.objects.grid().count(), 0);
            assert!(crate::race::Course::new(&s, 0.0).is_ok());
        }
    }

    #[test]
    fn odd_names_survive_the_file() {
        let m = model();
        let mut d = first_settings(&m, "odd", None);
        for i in [2, 3] {
            set_treatment(&mut d.settings, &m, i, Reach::Material, KINDS[9].1).unwrap();
        }
        set_treatment(&mut d.settings, &m, 2, Reach::Object, KINDS[6].1).unwrap();
        let back = Settings::parse_draft(&d.to_string()).unwrap();
        assert_eq!(back.settings.rules, d.settings.rules);
        assert_eq!(kind(treatment(&back.settings, &m, &m.parts[3])), Some(9));
        assert_eq!(kind(treatment(&back.settings, &m, &m.parts[2])), Some(6));
        assert_eq!(kind(treatment(&back.settings, &m, &m.parts[0])), Some(1));
    }
}
