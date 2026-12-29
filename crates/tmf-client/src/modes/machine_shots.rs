//! Pictures of the gates, lifts, plates and switches beside blocks of the game, by day and by night: `TMF_SHOTS=<folder>`,
//! `cargo test -p tmf-client --features fv -- --ignored pictures_of_the_machines`.

use glam::Vec3;

use super::portal_tracks::{Recipe, catalog};
use super::shots;

/// The road goes north, the gates stand across it and beside it.
const PLACE: &str = "
name Machines
uid OpenTMF_Machines
text needs machines
block StadiumRoadMainStartLine 16 1 3 N
block StadiumRoadMain 16 1 4 N to 16 1 6
block StadiumRoadMainCheckpoint 16 1 7 N
block StadiumRoadMain 16 1 8 N to 16 1 17
block StadiumRoadMainFinishLine 16 1 18 N
block StadiumCircuitBase 18 1 6 N
block StadiumCircuitBase 18 1 11 N to 18 2 11
block StadiumPlatformWall2 14 1 12 W
block StadiumPlatformRoad 18 1 15 N
block StadiumTube 13 1 8 N to 13 1 10 air
text gate 528 9.3 208 0 16 7 1 slide
text gate 528 9.3 336 0 16 7 2 roll
text gate 528 9.3 432 0 16 12.4 3 iris
text lift 592 16.0 528 0 16 16 0 16 0 6 on 4
text plate 528 9.3 270 0 10 6 1 latch
text switch 528 9.3 290 0 10 6 2 any 2 on 1
";

#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_the_machines() {
    let cat = catalog(&tmf_paths::find_packs(None).unwrap());
    for mood in ["Day", "Night"] {
        let file = std::env::temp_dir().join(format!("opentmf-machines-{mood}.Challenge.Gbx"));
        std::fs::write(&file, Recipe::parse(&format!("{PLACE}mood {mood}\n")).build(&cat)).unwrap();
        let mut stage = shots::Stage::new(&file);
        for (state, shut) in [("shut", 1.0), ("half", 0.5), ("open", 0.0)] {
            let things = stage.machines(Some(&[shut, shut, shut, 1.0 - shut]), shut < 1.0);
            for (name, eye, at) in [
                ("slide", Vec3::new(521.0, 12.0, 184.0), Vec3::new(530.0, 13.0, 214.0)),
                ("roll", Vec3::new(521.0, 12.0, 312.0), Vec3::new(530.0, 13.0, 342.0)),
                ("iris", Vec3::new(519.0, 12.5, 402.0), Vec3::new(530.0, 15.0, 438.0)),
                ("iris-near", Vec3::new(524.0, 12.0, 420.0), Vec3::new(534.0, 15.0, 434.0)),
                ("lift", Vec3::new(560.0, 16.0, 496.0), Vec3::new(592.0, 17.0, 528.0)),
                ("plate", Vec3::new(528.0, 14.0, 252.0), Vec3::new(528.0, 9.0, 280.0)),
                ("all", Vec3::new(490.0, 26.0, 160.0), Vec3::new(535.0, 10.0, 260.0)),
            ] {
                if shots::wanted(name) {
                    stage.save(&format!("{mood}-{name}-{state}"), &tmf_render::Camera::look_at(eye, at, 1.05, 16.0 / 9.0, 0.1, 5000.0), &things, None);
                }
            }
        }
    }
}
