//! Tailwind, the example of `docs/MODES.md`: every checkpoint gives a gust, the item button uses one. Built for the tests
//! only and in no menu. Copy this folder to begin a mode of your own.

mod rules;

use glam::{Mat4, Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_modes::CarView;
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};

use super::face::{Face, Moment, Noise, Out};
use super::registry::ModeEntry;
use super::start::Start;
use tmf_modes::Event;

pub static MODE: ModeEntry = ModeEntry { begin: Some(begin), button: Some("|Keys|TAILWIND"), example: true, ..ModeEntry::named("tailwind") };

fn begin(s: &mut Start) -> Box<dyn Face> {
    let players = s.players;
    s.rules(|g| g.with(Box::new(rules::Tailwind::new(players))));
    Box::new(Tailwind::default())
}

/// The picture: a small cube over the car for every gust in store.
#[derive(Default)]
struct Tailwind {
    cube: Option<DynamicMeshId>,
}

impl Face for Tailwind {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.cube = Some(scene.add_dynamic_mesh(&crate::mesh_gen::cube(), DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None }));
    }

    fn look(&mut self, m: &Moment, _: &[Event], out: &mut Out) {
        for seat in 0..m.seats {
            let of = |v: &tmf_modes::View| v.cars.get(m.first + seat).map_or(0, |c| c.charges);
            if of(m.view) > of(m.was) {
                out.noise(Noise { seat: Some(seat), sound: KartSound::Star, gain: 0.5, pan: 0.0, pitch: 1.2 });
            }
        }
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], _: &mut Out) {
        let Some(mesh) = self.cube else { return };
        for (car, state) in m.cars.iter().zip(&m.view.cars) {
            for i in 0..state.charges {
                let at = Vec3::from_array(car.position) + Vec3::Y * (2.2 + 0.4 * f32::from(i));
                let transform = Mat4::from_scale_rotation_translation(Vec3::splat(0.25), Quat::from_rotation_y(m.time), at);
                views.iter_mut().for_each(|v| v.push(DynamicObject { mesh, transform, tint: [0.6, 0.9, 1.0, 1.0] }));
            }
        }
    }

    fn status(&self, car: &CarView) -> Option<(&'static str, String)> {
        (car.charges > 0).then(|| ("|Modes|Tailwind", format!("{}/{}", car.charges, rules::MOST)))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Instant;

    use tmf_menu::screens::RaceHudValues;
    use tmf_scene::{CarState, RenderScene};

    use super::super::tests::Fake;
    use super::*;
    use crate::modes::attach_modes;

    /// The first car reaches its checkpoints earlier; only it uses what it gets.
    #[test]
    fn a_gust_comes_with_a_checkpoint_and_goes_with_the_button() {
        let ((a, pushed), (b, left_alone)) = (Fake::new(0.0, 50.0, 1e9), Fake::new(3.0, 50.0, 1e9));
        let (mut a, mut others, modes) = attach_modes(&[&MODE], a, vec![b], &Arc::default(), None, &RenderScene::default(), &[], true);
        let mut modes = modes.unwrap();
        let mut run = |ticks: u32| {
            std::thread::scope(|s| {
                s.spawn(|| a.step(ticks).unwrap());
                s.spawn(|| others[0].step(ticks).unwrap());
            });
        };
        let cars = [CarState::default(); 2];
        let mut frame = || {
            modes.frame(Instant::now(), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new(), Vec::new()]);
            let mut hud = RaceHudValues::default();
            modes.hud(0, &mut hud, Instant::now(), |t| t.trim_start_matches("|Modes|").into(), |_| String::new());
            (hud.positions.first().map(|p| (p.name.clone(), p.score.clone())), modes.noises().count(), modes.rules())
        };
        run(100);
        assert_eq!((frame().0, frame().1), (None, 0), "no checkpoint yet");
        run(150);
        let (card, noises, buttons) = frame();
        assert_eq!((card, noises), (Some(("Tailwind".into(), "1/3".into())), 2), "both have one");
        assert!(pushed.lock().unwrap().is_empty());
        buttons.press(0);
        run(60);
        assert_eq!(frame().0, None, "used");
        assert_eq!(pushed.lock().unwrap().len(), rules::TICKS as usize);
        assert!(left_alone.lock().unwrap().is_empty());
    }

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }

    /// Nothing in the whole program knows this mode but the folder it lives in and one line.
    #[test]
    fn a_mode_is_a_folder_and_one_line() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let own = crates.join("tmf-client/src/modes/tailwind");
        let mut all = Vec::new();
        for c in std::fs::read_dir(crates).unwrap().flatten().map(|e| e.path().join("src")).filter(|p| p.is_dir()) {
            sources(&c, &mut all);
        }
        assert!(all.iter().filter(|p| p.starts_with(&own)).count() > 1);
        let mut lines = Vec::new();
        for p in all.iter().filter(|p| !p.starts_with(&own)) {
            let text = String::from_utf8_lossy(&std::fs::read(p).unwrap()).to_lowercase();
            lines.extend(text.lines().filter(|l| l.contains("tailwind")).map(|l| (p.clone(), l.trim().to_string())));
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].0.ends_with("src/modes.rs") && lines[0].1.starts_with("#[cfg(test)]"), "{lines:?}");
    }
}
