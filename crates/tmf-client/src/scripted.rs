//! Test hook `TMF_DRIVE=<replay>`: a live simulation that is fed the inputs of a replay, so automated runs
//! can drive a track to the finish (result screen, replay controls) without a keyboard. `<a>;<b>;...`: each run
//! after the first takes the next replay, the last one for good. `gas <ms> <ms> ...`: accelerates from the first time to the
//! second and so on, without a replay; `gas ...;gas ...`: the players of a split screen in turn.
//! `run <file>`: with portals, see `modes/portal/run.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};

use tmf_physics::ForeverSimulation;
use tmf_scene::{
    CameraPose, CarModel, Input, InputAction, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult, SimSnapshot,
    Simulation, WheelState,
};

pub struct ScriptedSim {
    inner: Box<dyn Simulation>,
    /// Inputs of the runs to come.
    later: std::collections::VecDeque<(Vec<Input>, Vec<i64>)>,
    events: Vec<Input>,
    times: Vec<i64>,
    next: usize,
    race_time_ms: i64,
}

impl ScriptedSim {
    pub fn new(inner: Box<dyn Simulation>, replays: &[ForeverSimulation]) -> SimResult<ScriptedSim> {
        let mut later = replays.iter().map(Self::inputs_of).collect::<SimResult<std::collections::VecDeque<_>>>()?;
        let (events, times) = later.pop_front().unwrap_or_default();
        Ok(ScriptedSim { inner, later, events, times, next: 0, race_time_ms: 0 })
    }

    /// `times`: when the accelerator is pressed, released, pressed ...
    pub fn gas(inner: Box<dyn Simulation>, times: Vec<i64>) -> ScriptedSim {
        let events = (0..times.len()).map(|i| Input::Switch { action: InputAction::Accelerate, pressed: i % 2 == 0 }).collect();
        ScriptedSim { inner, later: Default::default(), events, times, next: 0, race_time_ms: 0 }
    }

    pub fn gas_times(of: &str) -> Option<Vec<i64>> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let all = of.split(';').map(|p| p.trim().strip_prefix("gas ")?.split_whitespace().map(|t| t.parse().ok()).collect()).collect::<Option<Vec<Vec<i64>>>>()?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed) % all.len();
        all.into_iter().nth(n)
    }

    fn inputs_of(replay: &ForeverSimulation) -> SimResult<(Vec<Input>, Vec<i64>)> {
        let mut events = Vec::new();
        let mut times = Vec::new();
        for e in replay.inputs()? {
            let pressed = e.switch_state == 1;
            // Actions are FV_ACTION_* of tmf-physics-sys.
            let input = match e.action {
                1 => Input::Switch { action: InputAction::Accelerate, pressed },
                3 => Input::Switch { action: InputAction::Brake, pressed },
                4 => Input::Steer(e.analog as f32 / 65536.0),
                5 => Input::Switch { action: InputAction::SteerLeft, pressed },
                6 => Input::Switch { action: InputAction::SteerRight, pressed },
                _ => continue,
            };
            events.push(input);
            times.push(i64::from(e.time_ms));
        }
        Ok((events, times))
    }

    fn feed_due(&mut self) -> SimResult<()> {
        // An event stamped T acts on the tick ending at T.
        while self.next < self.events.len() && self.times[self.next] <= self.race_time_ms + 10 {
            self.inner.push_input(self.events[self.next])?;
            self.next += 1;
        }
        Ok(())
    }
}

impl Simulation for ScriptedSim {
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        self.feed_due()?;
        let s = self.inner.step(ticks)?;
        self.race_time_ms = s.race_time_ms as i64;
        Ok(s)
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        if self.race_time_ms > 0 && let Some(run) = self.later.pop_front() {
            (self.events, self.times) = run;
        }
        self.next = 0;
        self.race_time_ms = 0;
        self.inner.restart()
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
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn body_tilt(&self) -> Option<tmf_scene::BodyTilt> {
        self.inner.body_tilt()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.inner.race_camera(which)
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.inner.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.inner.instance_block_names()
    }
    fn motion(&self) -> Option<tmf_scene::CarMotion> {
        self.inner.motion()
    }
    fn set_motion(&mut self, motion: &tmf_scene::CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)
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
}
