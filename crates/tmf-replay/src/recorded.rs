//! Replay playback with the recorded samples as the reference. The run is simulated as long as it stays on the samples;
//! from the first one it misses, and from the start for replays that cannot be simulated
//! ([`crate::legacy::recorded_only`]), the car's state comes from the samples. Track, car model and cameras are
//! ForeverValidator's in both cases.

use std::path::Path;

use tmf_physics::ForeverSimulation;
use tmf_physics_sys::FvStateView;
use tmf_scene::{
    BodyTilt, CameraPose, CarModel, Input, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimError, SimResult, SimSnapshot,
    Simulation, TICK_MS, WheelSlip, WheelState,
};

use crate::file::ReplayFile;
use crate::ghost::GhostTrack;

/// A simulated position further than this from its sample ends the simulation; exact runs have identical bits.
const TOLERANCE_M: f32 = 0.01;

pub struct RecordedRun {
    track: ForeverSimulation,
    run: GhostTrack,
    start: FvStateView,
    tick: u64,
    simulated: bool,
    recorded: bool,
}

impl RecordedRun {
    /// `challenge`: the replay's track ([`crate::legacy::write_challenge`]).
    pub fn open(packs: &Path, challenge: &Path, replay: &ReplayFile) -> SimResult<RecordedRun> {
        let run = GhostTrack::from_file_ghost(replay, 0)?;
        let track = ForeverSimulation::open(packs, challenge, Mode::Live)?;
        let start = *track.raw_state();
        let mut sim = RecordedRun { track, run, start, tick: 0, simulated: false, recorded: true };
        sim.show()?;
        Ok(sim)
    }

    /// `sim`: the replay in `Mode::Replay`, not stepped yet. A replay without samples is given back.
    pub fn guard(sim: ForeverSimulation, replay: &ReplayFile) -> Result<RecordedRun, Box<ForeverSimulation>> {
        match GhostTrack::from_file_ghost(replay, 0) {
            Ok(run) => {
                let start = *sim.raw_state();
                Ok(RecordedRun { track: sim, run, start, tick: 0, simulated: true, recorded: false })
            }
            Err(_) => Err(Box::new(sim)),
        }
    }

    /// Whether the samples have taken over.
    pub fn is_recorded(&self) -> bool {
        self.recorded
    }

    pub fn visual_errors(&self) -> &[String] {
        self.track.visual_errors()
    }

    fn end_ms(&self) -> u32 {
        self.run.finish_ms.unwrap_or_else(|| self.run.duration_ms())
    }

    fn show(&mut self) -> SimResult<SimSnapshot> {
        let time = (self.tick * u64::from(TICK_MS)) as u32;
        let (state, suspension) = state_at(&self.run, &self.start, time).ok_or_else(|| SimError("replay without samples".into()))?;
        self.track.show_state(state, suspension)
    }
}

fn off_the_samples(run: &GhostTrack, time: u32, position: [f32; 3]) -> bool {
    let grid = time + run.lag_ms;
    if time == 0 || run.period_ms == 0 || !grid.is_multiple_of(run.period_ms) {
        return false;
    }
    run.ticks.get((grid / run.period_ms) as usize).is_some_and(|s| {
        (0..3).map(|k| (s.position[k] - position[k]).powi(2)).sum::<f32>() > TOLERANCE_M * TOLERANCE_M
    })
}

/// The run's state at `time`: poses between two samples are interpolated, wheel contacts and controls are those of the
/// sample before.
fn state_at(run: &GhostTrack, start: &FvStateView, time: u32) -> Option<(FvStateView, [f32; 4])> {
    let pose = run.pose_at(f64::from(time))?;
    let grid = if time > 0 { time + run.lag_ms } else { 0 };
    let last = run.ticks.len() - 1;
    let i = ((grid / run.period_ms) as usize).min(last);
    let f = if i == last { 0.0 } else { (grid % run.period_ms) as f32 / run.period_ms as f32 };
    let (a, b) = (&run.ticks[i].vehicle, &run.ticks[(i + 1).min(last)].vehicle);
    let mix = |a: f32, b: f32| a + (b - a) * f;

    let mut s = *start;
    s.tick = u64::from(time / TICK_MS);
    s.time_ms = u64::from(time);
    s.car.position = pose.position;
    s.car.rotation = pose.rotation;
    s.car.linear_speed = pose.velocity;
    s.car.angular_speed = a.angular_velocity();
    s.car.signed_speed = mix(a.forward_speed(), b.forward_speed());
    s.car.rpm = mix(a.rpm(), b.rpm());
    s.car.turbo = f32::from(u8::from(a.turbo()));
    s.car.turbo_type = u32::from(a.turbo());
    for w in 0..4 {
        let contact = a.contact(w);
        s.car.wheel_contact[w] = u8::from(contact);
        s.car.wheel_has_surface[w] = u8::from(contact);
        s.car.wheel_surface[w] = if contact { u16::from(a.surface(w)) } else { u16::MAX };
        s.car.wheel_sliding[w] = u8::from(a.sliding(w));
    }
    s.car.burning = u8::from(a.burnout());
    s.accelerate = a.gas();
    s.brake = a.brake();
    s.steering = a.steer();

    // The splits include the lap lines and the finish; FV counts neither as a checkpoint.
    let finished = run.finish_ms.is_some_and(|t| time >= t);
    let splits = run.checkpoint_ms.iter().filter(|&&t| t <= time && Some(t) != run.finish_ms).count() as u32;
    s.completed_laps = splits / (start.checkpoints_total + 1);
    s.checkpoints_collected = splits - s.completed_laps;
    if finished {
        s.completed_laps = start.total_laps;
        s.race_completed = 1;
        s.has_finish_time = 1;
        s.finish_time_ms = run.finish_ms?;
    }
    Some((s, std::array::from_fn(|w| mix(a.suspension(w), b.suspension(w)))))
}

impl Simulation for RecordedRun {
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.track.render_scene()
    }
    fn mode(&self) -> Mode {
        Mode::Replay
    }
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let end = u64::from(self.end_ms().div_ceil(TICK_MS));
        for _ in 0..ticks {
            if !self.recorded {
                let s = self.track.step(1)?;
                self.recorded = off_the_samples(&self.run, s.race_time_ms as u32, s.car.position);
                if !self.recorded {
                    continue;
                }
                self.tick = s.tick;
                self.show()?;
                continue;
            }
            if self.tick >= end {
                break;
            }
            self.tick += 1;
            self.show()?;
        }
        self.track.snapshot()
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.track.snapshot()
    }
    fn push_input(&mut self, _input: Input) -> SimResult<()> {
        Ok(())
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.track.restart()?;
        self.tick = 0;
        self.recorded = !self.simulated;
        if self.recorded { self.show() } else { self.track.snapshot() }
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.track.car_model()
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.track.wheel_states()
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.track.wheel_ground()
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.track.wheel_slip()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.track.body_tilt()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.track.turbo_type()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.track.race_camera(which)
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.track.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.track.instance_block_names()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ghost::{GhostSource, GhostTick};

    fn run(checkpoint_ms: Vec<u32>) -> GhostTrack {
        let tick = |x: f32| GhostTick::new([x, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [0.0; 3]);
        GhostTrack {
            source: GhostSource::RecordedSamples,
            period_ms: 100,
            lag_ms: 10,
            ticks: (0..=10).map(|i| tick(i as f32)).collect(),
            finish_ms: checkpoint_ms.last().copied(),
            checkpoints_total: checkpoint_ms.len() as u32,
            checkpoint_ms,
            map_uid: String::new(),
            player: String::new(),
            avatar: String::new(),
        }
    }

    #[test]
    fn laps_checkpoints_and_finish_follow_the_splits() {
        let start = FvStateView { checkpoints_total: 1, total_laps: 2, ..Default::default() };
        let run = run(vec![200, 400, 600, 800]);
        let at = |t| {
            let (s, _) = state_at(&run, &start, t).unwrap();
            (s.checkpoints_collected, s.completed_laps, s.race_completed)
        };
        assert_eq!([at(0), at(200), at(400), at(600), at(790)], [(0, 0, 0), (1, 0, 0), (1, 1, 0), (2, 1, 0), (2, 1, 0)]);
        assert_eq!(at(800), (2, 2, 1));
    }

    #[test]
    fn only_a_position_off_its_own_sample_ends_the_simulation() {
        let run = run(vec![800]);
        assert!(!off_the_samples(&run, 90, [1.005, 0.0, 0.0]));
        assert!(off_the_samples(&run, 90, [1.02, 0.0, 0.0]));
        assert!(!off_the_samples(&run, 100, [5.0, 0.0, 0.0]), "between two samples");
        assert!(!off_the_samples(&run, 5000, [5.0, 0.0, 0.0]), "past the last sample");
    }

    #[test]
    fn positions_lie_on_the_sample_grid() {
        let start = FvStateView::default();
        let run = run(vec![800]);
        let x = |t| state_at(&run, &start, t).unwrap().0.car.position[0];
        assert_eq!([x(0), x(90), x(190)], [0.0, 1.0, 2.0]);
        assert!((x(140) - 1.5).abs() < 1e-6);
    }
}
