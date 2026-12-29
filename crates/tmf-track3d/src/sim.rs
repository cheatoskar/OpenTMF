//! Puts the race rules and the picture of a [`Track`] around a simulation that already collides with it.

use std::sync::Arc;

use tmf_scene::{
    BodyTilt, CameraPose, CarModel, CarMotion, Input, InputAction, Mode, RaceCamera, RenderLayer, RenderScene, SimResult,
    SimSnapshot, Simulation, WheelSlip, WheelState,
};

use crate::Track;
use crate::race::{Passed, Progress};

/// Height of the car origin over the ground point of a start or checkpoint. The car drops the rest, as it does from
/// the start blocks of the game.
pub const DROP_M: f32 = 0.6;

pub struct Track3dSim {
    inner: Box<dyn Simulation>,
    track: Arc<Track>,
    progress: Progress,
    position: [f32; 3],
    /// Respawns done here; the inner simulation counts those to the start.
    respawns: u32,
    inner_respawns: u32,
    finish_ms: Option<u32>,
    cannot_move: bool,
}

impl Track3dSim {
    pub fn new(inner: Box<dyn Simulation>, track: Arc<Track>) -> SimResult<Track3dSim> {
        let s = inner.snapshot()?;
        Ok(Track3dSim {
            inner,
            track,
            progress: Progress::default(),
            position: s.car.position,
            respawns: 0,
            inner_respawns: s.respawn_count,
            finish_ms: None,
            cannot_move: false,
        })
    }

    fn dressed(&self, mut s: SimSnapshot) -> SimSnapshot {
        let c = &self.track.course;
        s.checkpoints_collected = self.progress.checkpoints;
        s.checkpoints_total = c.checkpoints.len() as u32;
        s.laps_completed = self.progress.laps;
        s.laps_total = c.laps;
        s.race_completed = self.progress.finished;
        s.finish_time_ms = self.finish_ms;
        s.respawn_count += self.respawns;
        s.stunts_score = None;
        s
    }

    fn tick(&mut self) -> SimResult<SimSnapshot> {
        let s = self.inner.step(1)?;
        let from = std::mem::replace(&mut self.position, s.car.position);
        // The inner respawn moved the car: its way is no driving.
        if std::mem::replace(&mut self.inner_respawns, s.respawn_count) == s.respawn_count
            && self.progress.advance(&self.track.course, from, self.position).contains(&Passed::Finish)
        {
            self.finish_ms = Some(u32::try_from(s.race_time_ms).unwrap_or(u32::MAX));
        }
        if self.position[1] < self.track.course.fall_below {
            self.respawn()?;
            return self.inner.snapshot().map(|s| self.dressed(s));
        }
        Ok(self.dressed(s))
    }

    /// To the last checkpoint; without one, or when the simulation cannot move the car, its own respawn to the start.
    fn respawn(&mut self) -> SimResult<()> {
        if let Some(place) = self.progress.respawn.filter(|_| !self.cannot_move) {
            let motion = crate::standing(&place);
            match self.inner.set_motion(&motion) {
                Ok(()) => {
                    self.position = motion.position;
                    self.respawns += 1;
                    return Ok(());
                }
                Err(e) => {
                    eprintln!("Track3d: respawn leads to the start ({e})");
                    self.cannot_move = true;
                }
            }
        }
        for pressed in [true, false] {
            self.inner.push_input(Input::Switch { action: InputAction::Respawn, pressed })?;
        }
        Ok(())
    }
}

impl Simulation for Track3dSim {
    /// The sky of the carrier map and the model.
    fn render_scene(&self) -> SimResult<RenderScene> {
        let sky = self.inner.render_scene()?;
        let v = &self.track.visual;
        let mut out = RenderScene {
            map_name: self.track.settings.name.clone(),
            meshes: v.meshes.clone(),
            materials: v.materials.clone(),
            instances: v.instances.clone(),
        };
        for i in sky.instances.into_iter().filter(|i| i.layer == RenderLayer::Background) {
            let (Some(mesh), Some(material)) = (sky.meshes.get(i.mesh as usize), sky.materials.get(i.material as usize)) else {
                continue;
            };
            out.instances.push(tmf_scene::Instance { mesh: out.meshes.len() as u32, material: out.materials.len() as u32, ..i });
            out.meshes.push(mesh.clone());
            out.materials.push(material.clone());
        }
        Ok(out)
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            last = Some(self.tick()?);
        }
        last.map_or_else(|| self.snapshot(), Ok)
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot().map(|s| self.dressed(s))
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        match input {
            Input::Switch { action: InputAction::Respawn, pressed: true } if !self.progress.finished => self.respawn(),
            Input::Switch { action: InputAction::Respawn, .. } => Ok(()),
            _ => self.inner.push_input(input),
        }
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        let s = self.inner.restart()?;
        self.progress = Progress::default();
        self.position = s.car.position;
        self.respawns = 0;
        self.inner_respawns = s.respawn_count;
        self.finish_ms = None;
        Ok(self.dressed(s))
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.inner.car_model()
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.inner.wheel_states()
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.inner.wheel_ground()
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.inner.wheel_slip()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.inner.body_tilt()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.inner.race_camera(which)
    }
    fn motion(&self) -> Option<CarMotion> {
        self.inner.motion()
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)?;
        self.position = motion.position;
        Ok(())
    }
    fn set_portals(&mut self, portals: &[tmf_scene::PortalHole]) -> bool {
        self.inner.set_portals(portals)
    }
    fn set_lifts(&mut self, lifts: &[tmf_scene::LiftBox]) -> bool {
        self.inner.set_lifts(lifts)
    }
    fn portal_inside(&self) -> Option<usize> {
        self.inner.portal_inside()
    }
    fn car_body(&self) -> Option<tmf_scene::CarBody> {
        self.inner.car_body()
    }
    // `render_scene_extras` and `instance_block_names` describe the carrier map's blocks: left at their defaults.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Model, ModelMaterial, Part};
    use crate::settings::Settings;
    use tmf_scene::{Instance, Material, Mesh, SimError};

    /// Drives along +X with a fixed way per tick.
    struct Rail {
        s: SimSnapshot,
        step_x: f32,
        step_y: f32,
        movable: bool,
    }

    impl Simulation for Rail {
        fn render_scene(&self) -> SimResult<RenderScene> {
            let instance = |layer, mesh| Instance {
                mesh,
                material: mesh,
                transform: [[0.0; 4]; 4],
                layer,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            };
            Ok(RenderScene {
                map_name: "carrier".into(),
                meshes: vec![Mesh::default(); 2],
                materials: vec![Material { source_path: "block".into(), ..Default::default() }, Material { source_path: "sky".into(), ..Default::default() }],
                instances: vec![instance(RenderLayer::World, 0), instance(RenderLayer::Background, 1)],
            })
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            assert_eq!(ticks, 1, "every tick has to be seen");
            self.s.tick += 1;
            self.s.race_time_ms += 10;
            self.s.car.position[0] += self.step_x;
            self.s.car.position[1] += self.step_y;
            Ok(self.s.clone())
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            Ok(self.s.clone())
        }
        fn push_input(&mut self, input: Input) -> SimResult<()> {
            if input == (Input::Switch { action: InputAction::Respawn, pressed: true }) {
                self.s.car.position = [0.0, 0.5, 0.0];
                self.s.respawn_count += 1;
            }
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            self.s = SimSnapshot::default();
            self.s.car.position = [0.0, 0.5, 0.0];
            Ok(self.s.clone())
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            if !self.movable {
                return Err(SimError("fixed".into()));
            }
            self.s.car.position = m.position;
            self.s.car.rotation = m.rotation;
            Ok(())
        }
    }

    /// Checkpoint at 10 m, finish at 20 m, 2.5 m per tick.
    fn sim(movable: bool, laps: u32) -> Track3dSim {
        let settings = Settings::parse(&format!(
            "name = T\nlaps = {laps}\nstart = 0 0 0 90\ncheckpoint = 10 0 0 90 10 5 0.2\nfinish = 20 0 0 90 10 5 0.2\nfall_below = -5"
        ))
        .unwrap();
        let part = Part {
            positions: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 9.0], [9.0, 0.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        };
        let model = Model { materials: vec![ModelMaterial::named("road")], parts: vec![part], ..Default::default() };
        let mut rail = Rail { s: SimSnapshot::default(), step_x: 2.4, step_y: 0.0, movable };
        rail.restart().unwrap();
        Track3dSim::new(Box::new(rail), Track::build(&model, settings).unwrap()).unwrap()
    }

    fn respawn(s: &mut Track3dSim) {
        s.push_input(Input::Switch { action: InputAction::Respawn, pressed: true }).unwrap();
        s.push_input(Input::Switch { action: InputAction::Respawn, pressed: false }).unwrap();
    }

    #[test]
    fn a_run_collects_the_checkpoint_and_finishes() {
        let mut s = sim(true, 1);
        assert_eq!((s.snapshot().unwrap().checkpoints_total, s.snapshot().unwrap().laps_total), (1, 1));
        // 4 ticks: 9.6 m, 5 ticks: 12 m.
        assert_eq!(s.step(4).unwrap().checkpoints_collected, 0);
        assert_eq!(s.step(1).unwrap().checkpoints_collected, 1);
        let end = s.step(10).unwrap();
        assert!(end.race_completed);
        assert_eq!((end.finish_time_ms, end.laps_completed, end.tick), (Some(90), 1, 15), "21.6 m after 9 ticks");
        let again = s.restart().unwrap();
        assert_eq!((again.checkpoints_collected, again.race_completed, again.finish_time_ms), (0, false, None));
        assert_eq!(s.step(15).unwrap().finish_time_ms, Some(90), "the same run again");
    }

    #[test]
    fn respawn_goes_to_the_last_checkpoint() {
        let mut s = sim(true, 1);
        s.step(2).unwrap();
        respawn(&mut s);
        assert_eq!((s.snapshot().unwrap().car.position[0], s.snapshot().unwrap().respawn_count), (0.0, 1), "none yet: start");
        s.step(6).unwrap();
        respawn(&mut s);
        let at = s.snapshot().unwrap();
        assert_eq!((at.car.position, at.respawn_count, at.checkpoints_collected), ([10.0, DROP_M, 0.0], 2, 1));
        assert!(s.step(5).unwrap().race_completed);
    }

    #[test]
    fn respawn_without_a_movable_car_leads_to_the_start() {
        let mut s = sim(false, 1);
        s.step(6).unwrap();
        respawn(&mut s);
        let at = s.snapshot().unwrap();
        assert_eq!((at.car.position[0], at.respawn_count, at.checkpoints_collected), (0.0, 1, 1), "the checkpoint stays");
    }

    #[test]
    fn a_fallen_car_is_put_back() {
        let mut s = sim(true, 1);
        s.step(5).unwrap();
        s.set_motion(&CarMotion { position: [15.0, -5.5, 0.0], ..Default::default() }).unwrap();
        let at = s.step(1).unwrap();
        assert_eq!((at.car.position, at.respawn_count), ([10.0, DROP_M, 0.0], 1));
    }

    #[test]
    fn the_scene_keeps_only_the_sky_of_the_carrier() {
        let scene = sim(true, 1).render_scene().unwrap();
        assert_eq!((scene.map_name.as_str(), scene.instances.len()), ("T", 2));
        for i in &scene.instances {
            let m = &scene.materials[i.material as usize].source_path;
            assert_eq!(i.layer == RenderLayer::Background, m == "sky", "{m}");
        }
        assert_eq!(scene.meshes[scene.instances[0].mesh as usize].indices.len(), 3);
    }
}
