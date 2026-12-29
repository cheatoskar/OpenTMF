//! Pictures for the README: `TMF_SHOTS=<folder>`,
//! `cargo test -p tmf-client --features fv -- --ignored pictures_for_the_readme`.

use std::sync::Arc;
use std::time::Instant;

use glam::{Quat, Vec3};
use tmf_modes::football::{Pitch, arena::Size};
use tmf_scene::CarState;

use super::portal_tracks::{Recipe, catalog};
use super::shots::{self, Stage};
use super::*;
use crate::interp::{InterpolatedCar, interpolate};

const SIDE: f32 = 16.0 / 9.0;

#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_for_the_readme_football() {
    let file = arena::file(Size::Small);
    let course = Arc::new(arena::course_of(&file));
    let pitch = Pitch::of(&course.objects).unwrap();
    let mut stage = Stage::new(&file);
    let hub = Hub::new(Game::new(4, 1).with_football(&course.objects));
    let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], hub, 0, 4, &course, true);
    modes.load_shapes(&mut stage.scene);
    let ball = modes.match_seen().unwrap().1;
    let at = |a: [f32; 3]| Vec3::from_array(pitch.world(a));
    let along = (at([0.0, 0.0, 1.0]) - at([0.0, 0.0, 0.0])).normalize();
    let aside = (at([1.0, 0.0, 0.0]) - at([0.0, 0.0, 0.0])).normalize();
    // From the ball: aside, up and along; how far the nose is turned from the goal, and how far it is up.
    let stands = [([1.0, -0.6, -5.2], 8.0f32, 24.0f32), ([-3.0, -2.4, 12.0], 196.0, 0.0), ([-11.0, -2.4, -9.0], 25.0, 0.0), ([10.0, -2.4, 17.0], 215.0, 0.0)];
    let cars: Vec<InterpolatedCar> = arena::first_pictures(&file, 2)
        .iter()
        .zip(stands)
        .map(|((_, f), ([x, y, z], turn, nose))| {
            let mut c = InterpolatedCar::default();
            interpolate(f, f, 1.0, &mut c);
            let mut to = ball + aside * x + along * z + Vec3::Y * y;
            if nose == 0.0 {
                to.y = c.car.position[1];
            }
            let heading = along.x.atan2(along.z) + turn.to_radians();
            c.car.position = to.to_array();
            c.car.rotation = (Quat::from_rotation_y(heading) * Quat::from_rotation_x(-nose.to_radians())).to_array();
            c
        })
        .collect();
    let states: Vec<&CarState> = cars.iter().map(|c| &c.car).collect();
    let mut views = vec![Vec::new()];
    modes.frame(Instant::now(), 1.0, &states, &mut views);
    cars.iter().for_each(|c| crate::split::push_car(stage.gpu.car.as_ref(), c, false, &mut views[0]));
    for (name, eye, to) in [("a", [5.5, 0.2, -13.0], [-0.5, 1.2, 8.0]), ("b", [9.0, 1.6, -8.0], [-1.5, 0.4, 4.0]), ("c", [-7.0, 0.8, -15.0], [1.0, 1.5, 8.0])] {
        let of = |a: [f32; 3]| ball + aside * a[0] + along * a[2] + Vec3::Y * a[1];
        stage.save(&format!("football-{name}"), &tmf_render::Camera::look_at(of(eye), of(to), 1.0, SIDE, 0.2, 5000.0), &views[0], modes.puffs());
    }
}

const PARTS: &str = "
name Parts
uid OpenTMF_Parts
mood Sunset
text needs machines
block StadiumRoadMainStartLine 16 1 3 N
block StadiumRoadMain 16 1 4 N to 16 1 17
block StadiumRoadMainFinishLine 16 1 18 N
block StadiumPlatformRoad 18 1 8 N to 19 1 10
block StadiumPlatformRoad 18 4 12 N to 19 4 13
block StadiumCircuitBase 14 1 9 N
text gate 528 9.3 272 0 16 12.4 1 iris
text gate 528 9.3 336 0 16 7 2 roll
text gate 528 9.3 400 0 16 7 3 slide
text lift 592 16.0 336 0 16 16 0 16 0 6 on 4
text plate 528 9.3 240 0 10 6 1 latch
text jump 592 16.1 288 0 10 6 0 16 6
";

#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_for_the_readme_parts() {
    let cat = catalog(&tmf_paths::find_packs(None).unwrap());
    let file = std::env::temp_dir().join("opentmf-readme-parts.Challenge.Gbx");
    std::fs::write(&file, Recipe::parse(PARTS).build(&cat)).unwrap();
    let mut stage = Stage::new(&file);
    // Until the car has settled on its springs.
    let mut car = (0..60).map(|_| stage.start_car().0).last().unwrap();
    car.car.position = [529.0, car.car.position[1], 232.0];
    car.car.rotation = Quat::IDENTITY.to_array();
    let mut things = stage.machines(Some(&[0.45, 1.0, 0.0, 0.6]), true);
    crate::split::push_car(stage.gpu.car.as_ref(), &car, false, &mut things);
    for (name, eye, at) in [("a", [521.5, 12.2, 219.0], [531.0, 13.6, 262.0]), ("b", [535.0, 11.6, 221.0], [525.0, 13.6, 260.0]), ("c", [521.0, 17.0, 214.0], [540.0, 11.0, 290.0])] {
        if shots::wanted(name) {
            stage.save(&format!("parts-{name}"), &tmf_render::Camera::look_at(eye.into(), at.into(), 1.0, SIDE, 0.2, 5000.0), &things, None);
        }
    }
}
