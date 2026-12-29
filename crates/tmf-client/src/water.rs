//! The camera that keeps above the water, on real tracks.

pub use tmf_render::water::{Water, WaterCamera};

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};
    use tmf_scene::RenderLayer;

    /// `TMF_WATER_TRACKS=<a.Gbx;b.Gbx>`: the water of real tracks (diagnosis).
    #[test]
    #[ignore = "needs the game data and the shim"]
    fn water_of_real_tracks() {
        let packs = tmf_paths::find_packs(None).expect("Packs");
        for t in std::env::var("TMF_WATER_TRACKS").unwrap_or_default().split(';').filter(|t| !t.is_empty()) {
            let path = std::path::Path::new(t);
            let env = crate::packs::track_environment(path).unwrap_or("Stadium");
            let sim = tmf_physics::ForeverSimulation::open(&packs, path, tmf_scene::Mode::Live).unwrap();
            let scene = tmf_scene::Simulation::render_scene(&sim).unwrap();
            let w = Water::of(&scene, env, |m| scene.materials[m].water || scene.materials[m].surface_id == 13);
            let mut tops: std::collections::BTreeMap<i32, usize> = Default::default();
            w.cells.values().for_each(|y| *tops.entry((y * 100.0).round() as i32).or_default() += 1);
            let range = |k: usize| w.cells.keys().map(|c| c[k]).fold((i32::MAX, i32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            let ground = scene.instances.iter().filter(|i| i.layer == RenderLayer::World).map(|i| i.transform[3][1]).fold(f32::MAX, f32::min);
            let car = tmf_scene::Simulation::snapshot(&sim).unwrap().car.position;
            println!("{t} | {env} | tops in cm {tops:?} | x {:?} z {:?} | open {} at {:?} | lowest part {ground} | car {car:?}", range(0), range(1), w.open.len(), w.open.first().map(|t| t[0]));
        }
    }

    /// Real cars driven into the pools of campaign tracks: full throttle, steering from a moment on, until one is below
    /// the surface. "Behind" and "Close" have to stay above it from the first tick to the last. `TMF_WATER_REPLAYS`: a
    /// folder for the replays of these drives.
    #[test]
    #[ignore = "needs the game data and the shim"]
    fn cameras_stay_dry_when_a_car_drives_into_a_pool() {
        use crate::camera::{CAM1_BEHIND, CAM2_CLOSE, CamMode, Camera};
        use tmf_scene::{Input, InputAction, Mode, Simulation};
        let kept_in = std::env::var_os("TMF_WATER_REPLAYS").map(std::path::PathBuf::from);
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let dir = packs.parent().unwrap().join("GameData/Tracks/Campaigns/Nations");
        let mut tracks: Vec<std::path::PathBuf> = Vec::new();
        for folder in std::fs::read_dir(&dir).unwrap() {
            tracks.extend(std::fs::read_dir(folder.unwrap().path()).into_iter().flatten().map(|e| e.unwrap().path()));
        }
        tracks.retain(|p| p.to_string_lossy().ends_with(".Challenge.Gbx"));
        tracks.sort();
        let (mut dips, mut kept) = (0, 0);
        for track in &tracks {
            let mut sim = tmf_physics::ForeverSimulation::open(&packs, track, Mode::Live).unwrap();
            let scene = sim.render_scene().unwrap();
            let water = std::sync::Arc::new(Water::of(&scene, "Stadium", |m| scene.materials[m].water || scene.materials[m].surface_id == 13));
            if water.is_empty() {
                continue;
            }
            let name = track.file_name().unwrap().to_string_lossy().into_owned();
            'runs: for from in (0..700).step_by(70) {
                for side in [InputAction::SteerLeft, InputAction::SteerRight] {
                    sim.restart().unwrap();
                    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
                    let mut cams = [CAM1_BEHIND, CAM2_CLOSE].map(|c| {
                        let mut cam = Camera::new();
                        cam.water = water.clone();
                        cam.set_mode(CamMode::Race(c));
                        (c, cam)
                    });
                    let mut rec = kept_in.as_ref().map(|dir| {
                        tmf_replay::RunRecorder::new(tmf_replay::ReplayStore::new(dir.clone()), tmf_replay::Player::default(), track).unwrap()
                    });
                    let mut wet = 0;
                    for tick in 0..1500 {
                        if tick == from {
                            sim.push_input(Input::Switch { action: side, pressed: true }).unwrap();
                        }
                        let snap = sim.step(1).unwrap();
                        if let Some(r) = &mut rec {
                            r.observe(&snap);
                        }
                        let (car, rot) = (Vec3::from_array(snap.car.position), Quat::from_array(snap.car.rotation));
                        wet += usize::from(water.over(car, 0.0).is_some());
                        for (which, cam) in &mut cams {
                            let raw = sim.race_camera(*which).unwrap();
                            cam.set_race_pose(&raw);
                            cam.keep_above_water(car, rot);
                            kept += usize::from(water.over(Vec3::from_array(raw.position), 0.0).is_some());
                            assert!(water.over(cam.pos, 0.0).is_none(), "{name}, {which:?}, tick {tick}: {:?}, car {car:?}", cam.pos);
                        }
                        if wet == 150 {
                            println!("{name}: steering {side:?} from {from}, below the surface since tick {}, car {car:?}, cameras {:?} {:?}", tick - 150, cams[0].1.pos, cams[1].1.pos);
                            dips += 1;
                            if let Some(r) = &rec {
                                println!("{}", r.save_as(&sim, &name.replace(".Challenge.Gbx", "")).unwrap().display());
                            }
                            break 'runs;
                        }
                    }
                }
            }
        }
        println!("{dips} cars in the water on {} tracks, {kept} poses would have been below", tracks.len());
        assert!(dips > 0 && kept > 0);
    }
}
