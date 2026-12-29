//! ForeverValidator physics behind [`tmf_scene::Simulation`].
//!
//! [`ForeverSimulation`] loads track and replay through `fv_shim.dll` (a C shim around ForeverValidator's
//! `PhysicsSandbox`) and computes bit-exactly like the game.
//!
//! # Timeline
//! Race time 0 is the end of the countdown (FV already computes the 2.6 s pre-start while loading).
//! A snapshot with `tick = n` describes the state after `n` ticks, `race_time_ms = n * 10`.
//!
//! # Live inputs
//! An event with timestamp `T` takes effect in FV on the tick that ends at race time `T`.
//! With the simulation at `t`, [`push_input`](Simulation::push_input) therefore writes the input
//! with `T = t + 10`: it takes effect exactly from the next computed tick, and the recorded
//! input list replays the run from the start exactly (see tests).
//! A timestamp `t` would also take effect on the next tick when live, but one tick earlier on
//! replay, so the run would not be reproducible.
//!
//! # Car model and cameras
//! A failure to load the car model or the race cameras does not fail `open`; the reason is kept in
//! [`ForeverSimulation::visual_errors`].

pub mod addition;
mod overtime;
pub mod sandbox;
pub mod static_mesh;
pub mod stunts;
pub mod visuals;

use std::path::Path;
use std::time::{Duration, Instant};

/// FV `PhysicsSandboxScenePurpose` of editor helper geometry. Value inferred from data (physics-probe
/// scene-dump, 45 Stadium replays): all 478 purpose-4 instances use `EditorHelpers.Material.Gbx` and
/// sit on checkpoint/start/finish blocks; no other purpose uses that material. Purpose 5 (presumably
/// the checkpoint trigger) never occurred, so it is not hidden on its own. Confirm the enum against
/// `PhysicsSandboxScenePurpose` in the FV source.
const PURPOSE_HELPER: u8 = 4;

/// TM never draws editor helpers (gate arrows, block markers) in a race.
fn hidden_in_race(purpose: u8, material_path: &str) -> bool {
    purpose == PURPOSE_HELPER || is_editor_helper_material(material_path)
}

/// FV puts only the Stadium sky (`Sky\Media\Material\Sky<Mood>`) into the background layer. The other
/// environments' sky domes (`IslandSky` for Island/Bay/Coast, `SpeedSky` for Desert/Snow/Rally; up to 17 km
/// wide) come as world geometry with purpose 9 (Island, Bay, Coast) or 0 (Desert, Snow, Rally) and would be
/// cut by the far plane. Data: scene-dump of the six campaign A1 tracks; no other material name ends in "Sky".
fn is_sky_dome(purpose: u8, material_path: &str) -> bool {
    let name = material_path.rsplit(['\\', '/']).next().unwrap_or(material_path).to_ascii_lowercase();
    (purpose == 0 || purpose == 9) && name.strip_suffix(".material.gbx").is_some_and(|stem| stem.ends_with("sky"))
}

fn is_editor_helper_material(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.eq_ignore_ascii_case("EditorHelpers.Material.Gbx")
}

use sandbox::{
    Backend, CameraRig, FvCameraPose, FvEllipsoid, FvInputEvent, FvStateView, OpenParams, Sandbox, SavedState,
    VehicleModelHandle,
};
use tmf_physics_sys as sys;
use tmf_scene::{
    CameraPose, CarModel, CarNotice, CarState, Ellipsoid, Input, InputAction, Instance, Material, Mesh, Mode, RaceCamera,
    BodyTilt, CarBody, CarMotion, LiftBox, LightmapCorpus, LinkedSolid, PortalHole, RaceRole, RaceTrigger, RenderDiagnostic, RenderDiagnosticCode, RenderLayer, RenderScene, RenderSceneExtras, SimError, SimResult, SimSnapshot, Simulation, Sprite, SpriteBatch, TICK_MS, Vertex, WheelSlip, WheelState,
};
use visuals::{WheelSetup, WheelTracker};

/// Initial simulation horizon in live mode.
///
/// FV rebuilds the control plan from race start to the horizon on every input change
/// (measured: ~55 ms at a 1 h horizon, ~3.5 ms at 2 min). The horizon therefore grows
/// step by step instead of being 1 h from the start.
pub const LIVE_HORIZON_CHUNK_MS: u32 = 30_000;
/// Remainder below which the live horizon is extended by [`LIVE_HORIZON_CHUNK_MS`].
pub const LIVE_HORIZON_MARGIN_MS: u32 = 5_000;
/// Upper bound of a live attempt.
pub const LIVE_HORIZON_MAX_MS: u32 = 3_600_000;

/// `EPlugSurfaceMaterialId_Asphalt`, the road of the Stadium.
const LIFT_SURFACE: u32 = 16;
/// A car moved farther than this between two ticks (portal, not a push) gets its race cameras placed behind it
/// again instead of letting them fly after it. Above the 2.8 m a car drives per tick at the game's speed limit.
pub const CAMERA_CUT_DISTANCE_M: f32 = 3.0;

/// Options for [`ForeverSimulation::open_with`].
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub backend: Backend,
}

impl Default for Options {
    fn default() -> Self {
        Options { backend: Backend::OptimizedCpu }
    }
}

/// Run-time measurements of the physics.
#[derive(Clone, Copy, Debug, Default)]
pub struct TickStats {
    pub ticks: u64,
    pub busy: Duration,
    /// Time spent feeding live inputs (control plan rebuild in FV).
    pub input_updates: u64,
    pub input_busy: Duration,
}

impl TickStats {
    pub fn per_tick(&self) -> Duration {
        if self.ticks == 0 {
            Duration::ZERO
        } else {
            Duration::from_nanos((self.busy.as_nanos() / u128::from(self.ticks)) as u64)
        }
    }
}

/// Version of the loaded library: only the same one drives the same times.
pub fn version() -> u32 {
    // SAFETY: no arguments, no state.
    unsafe { sys::fv_abi_version() }
}

/// Whether the loaded library lays the other grounds of `tmf_scene::Ground`. An older one races on grass there.
pub fn knows_grounds() -> bool {
    version() >= 17
}

#[derive(Clone, Copy, Debug, Default)]
struct HeldInputs {
    accelerate: bool,
    brake: bool,
    left: bool,
    right: bool,
    steer: i32,
}

pub struct ForeverSimulation {
    sandbox: Sandbox,
    /// What the track brings beside its blocks.
    addition: Option<std::sync::Arc<addition::Addition>>,
    start: SavedState,
    mode: Mode,
    car_ellipsoids: Vec<FvEllipsoid>,
    body: sys::FvBodyParams,
    has_portals: bool,
    /// Velocities of the lifts of this tick.
    lifts: Vec<[f32; 3]>,
    state: FvStateView,
    overtime: overtime::Overtime,
    /// Live: inputs not yet fed in (they take effect from the next tick).
    pending: Vec<FvInputEvent>,
    held: HeldInputs,
    /// Event time at which the inputs held after a respawn are set again; filled in just before the
    /// tick is computed, so inputs arriving after the respawn in the same tick are not overridden.
    reissue_at: Option<i32>,
    horizon_ms: u32,
    stats: TickStats,
    load_time: Duration,
    vehicle: Option<VehicleModelHandle>,
    wheel_setup: Option<WheelSetup>,
    wheels: WheelTracker,
    cameras: Option<CameraRig>,
    camera_poses: [FvCameraPose; sys::FV_CAMERA_PROFILE_COUNT],
    visual_errors: Vec<String>,
}

impl ForeverSimulation {
    /// Loads track and replay. `Mode::Replay` plays back the recorded inputs,
    /// `Mode::Live` starts fresh on the same track (canonical timeline without inputs).
    pub fn open(packs_dir: &Path, replay_path: &Path, mode: Mode) -> SimResult<Self> {
        Self::open_with(packs_dir, replay_path, mode, Options::default())
    }

    pub fn open_with(packs_dir: &Path, replay_path: &Path, mode: Mode, options: Options) -> SimResult<Self> {
        let started = Instant::now();
        let bytes = std::fs::read(replay_path)
            .map_err(|e| SimError(format!("Replay {} not readable: {e}", replay_path.display())))?;
        let name = replay_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let horizon = match mode {
            Mode::Replay => None,
            Mode::Live => Some(LIVE_HORIZON_CHUNK_MS),
        };
        let open = || Sandbox::open(&OpenParams { packs_dir, scenario_bytes: &bytes, scenario_name: &name, backend: options.backend, canonical_horizon_ms: horizon });
        // A mesh in place of the track leaves nothing of it, also not what it brings along.
        let addition = if static_mesh::replaces_track() { None } else { addition::of(&bytes, packs_dir).map_err(SimError)? };
        let (sandbox, state) = match &addition {
            Some(a) if !a.mesh.triangles.is_empty() => static_mesh::with_added_mesh(&a.mesh, open)?,
            _ => open()?,
        };
        let start = sandbox.capture()?;
        let car_ellipsoids = sandbox.car_ellipsoids()?;
        let body = sandbox.body_params()?;

        let mut visual_errors = Vec::new();
        let vehicle = VehicleModelHandle::load(packs_dir, state.vehicle_model)
            .map_err(|e| visual_errors.push(format!("Car model: {e}")))
            .ok();
        let wheel_setup = vehicle
            .as_ref()
            .and_then(|v| WheelSetup::from_model(v).map_err(|e| visual_errors.push(format!("Wheels: {e}"))).ok());
        let cameras = CameraRig::open(Some(&sandbox), packs_dir, state.vehicle_model)
            .map_err(|e| visual_errors.push(format!("Cameras: {e}")))
            .ok();

        let counts_stunts = state.has_stunts_score != 0;
        let limit = counts_stunts.then(|| tmf_gbx::scenario_parameters(&bytes).ok().flatten()).flatten();
        let limit = limit.map_or(overtime::DEFAULT_LIMIT_MS, |p| p.time_limit_ms);

        let mut sim = ForeverSimulation {
            sandbox,
            addition,
            start,
            mode,
            car_ellipsoids,
            body,
            has_portals: false,
            lifts: Vec::new(),
            horizon_ms: state.duration_ms as u32,
            state,
            overtime: overtime::Overtime::new(limit),
            pending: Vec::new(),
            held: HeldInputs::default(),
            reissue_at: None,
            stats: TickStats::default(),
            load_time: Duration::ZERO,
            vehicle,
            wheel_setup,
            wheels: WheelTracker::default(),
            cameras,
            camera_poses: Default::default(),
            visual_errors,
        };
        sim.reset_visuals()?;
        sim.load_time = started.elapsed();
        Ok(sim)
    }

    /// The lift of [`Simulation::set_lifts`] that carries the car.
    pub fn lift_under(&self) -> Option<usize> {
        self.sandbox.lift_under()
    }

    pub fn visual_errors(&self) -> &[String] {
        &self.visual_errors
    }

    /// Unfiltered FV render scene (diagnostics; [`Simulation::render_scene`] applies the visibility rules).
    pub fn raw_render_scene(&self) -> SimResult<sandbox::RenderSceneHandle> {
        self.sandbox.render_scene()
    }

    pub fn vehicle_model(&self) -> Option<&VehicleModelHandle> {
        self.vehicle.as_ref()
    }

    /// Indexed by `FV_CAMERA_RACE*`.
    pub fn raw_camera_poses(&self) -> &[FvCameraPose; sys::FV_CAMERA_PROFILE_COUNT] {
        &self.camera_poses
    }

    fn reset_visuals(&mut self) -> SimResult<()> {
        self.wheels.reset();
        self.read_suspension();
        self.camera_poses = Default::default();
        if let Some(rig) = self.cameras.as_mut() {
            rig.reset(&self.state)?;
            self.camera_poses = rig.update(&self.state)?;
        }
        Ok(())
    }

    fn read_suspension(&mut self) {
        self.wheels.set_suspension(self.sandbox.read_wheels().ok());
        self.wheels.turbo = if self.state.car.turbo_type == 0 { 0.0 } else { self.sandbox.turbo_progress().unwrap_or(0.0) };
    }

    /// Continues with `state` instead of a computed tick, for runs that are only recorded; wheels and cameras follow
    /// as after a step. `suspension`: travel per wheel as the game's ghost samples store it.
    pub fn show_state(&mut self, state: FvStateView, suspension: [f32; 4]) -> SimResult<SimSnapshot> {
        self.state = state;
        self.note_overtime();
        self.wheels.tick(&self.state, [0.0; 3], self.wheel_setup.as_ref());
        self.wheels.set_suspension(Some(sys::FvWheelSuspension {
            damper_absorb: suspension.map(|v| -v),
            ..Default::default()
        }));
        self.wheels.turbo = 0.0;
        if let Some(rig) = self.cameras.as_mut() {
            self.camera_poses = rig.update(&self.state)?;
        }
        Ok(self.snapshot_of(&self.state))
    }

    /// Time for `open` (packs, replay, track, render scene, pre-start).
    pub fn load_time(&self) -> Duration {
        self.load_time
    }

    pub fn tick_stats(&self) -> TickStats {
        self.stats
    }

    /// Raw FV state of the most recently computed tick.
    /// Damper absorb per wheel after the last tick (`None` with an unpatched FV).
    pub fn raw_wheel_suspension(&self) -> Option<sys::FvWheelSuspension> {
        self.wheels.damper()
    }

    pub fn raw_state(&self) -> &FvStateView {
        &self.state
    }

    /// Cumulative wheel revolutions since the start (not wrapped), as the visible wheels turn; `None` without
    /// a car model. Ghost samples store these (`tmf_replay::samples`).
    pub fn wheel_turns(&self) -> Option<[f64; 4]> {
        self.wheel_setup.as_ref().map(|s| self.wheels.turns(s))
    }

    /// Ticks that can still be computed until the end of the timeline
    /// (replay: until replay end; live: until [`LIVE_HORIZON_MAX_MS`]).
    pub fn remaining_ticks(&self) -> u64 {
        let end = match self.mode {
            Mode::Replay => self.state.duration_ms,
            Mode::Live => u64::from(LIVE_HORIZON_MAX_MS),
        };
        end.saturating_sub(self.state.time_ms) / u64::from(TICK_MS)
    }

    /// Precise finish time according to FV in ns (subtick estimate), if finished.
    pub fn precise_finish_ns(&self) -> Option<u64> {
        (self.state.has_finish_estimate != 0).then_some(self.state.finish_estimated_ns)
    }

    /// All inputs of the current timeline (live: including those fed in so far).
    pub fn inputs(&self) -> SimResult<Vec<FvInputEvent>> {
        self.sandbox.read_inputs()
    }

    /// Replaces the whole input list (timestamp = race time in ms, ascending).
    /// Past inputs (before the current race time) must stay unchanged; easiest to
    /// call right after [`restart`](Simulation::restart).
    pub fn replace_all_inputs(&mut self, events: &[FvInputEvent]) -> SimResult<()> {
        self.pending.clear();
        self.reissue_at = None;
        self.sandbox.replace_inputs(events)
    }

    pub fn collision_triangle_count(&self) -> SimResult<usize> {
        self.sandbox.collision_triangle_count()
    }

    /// Everything a car can hit, in the world.
    pub fn collision_triangles(&self) -> SimResult<Vec<sys::FvCollisionTriangle>> {
        self.sandbox.collision_triangles()
    }

    /// Collision ellipsoids of the car in vehicle-local space (static).
    pub fn local_car_ellipsoids(&self) -> &[FvEllipsoid] {
        &self.car_ellipsoids
    }

    fn snapshot_of(&self, s: &FvStateView) -> SimSnapshot {
        let car = &s.car;
        let rotation = car.rotation;
        SimSnapshot {
            tick: s.tick,
            race_time_ms: s.time_ms,
            car: CarState {
                position: car.position,
                rotation,
                linear_velocity: car.linear_speed,
                angular_velocity: car.angular_speed,
                signed_speed: car.signed_speed,
                gear: car.gear,
                rpm: car.rpm,
                wheel_contact: car.wheel_contact.map(|c| c != 0),
                burnout: car.burning != 0,
            },
            car_ellipsoids: self
                .car_ellipsoids
                .iter()
                .map(|e| Ellipsoid {
                    center: add(car.position, quat_rotate(rotation, e.center)),
                    radii: e.radii,
                    rotation: quat_mul(rotation, e.rotation),
                })
                .collect(),
            checkpoints_collected: s.checkpoints_collected,
            checkpoints_total: s.checkpoints_total,
            finish_time_ms: game_finish_time_ms(s),
            race_completed: s.race_completed != 0,
            laps_completed: s.completed_laps,
            laps_total: s.total_laps,
            respawn_count: s.respawn_count,
            stunts_score: (s.has_stunts_score != 0).then(|| self.overtime.score(s.time_ms, s.stunts_score)),
            notice: car_notice(car),
        }
    }

    fn note_overtime(&mut self) {
        let s = &self.state;
        let finish = (s.race_completed != 0).then(|| game_finish_time_ms(s).unwrap_or(s.time_ms as u32));
        self.overtime.tick(s.time_ms, s.stunts_score, finish);
    }

    /// Feeds pending live inputs (they take effect from the next tick).
    fn flush_pending(&mut self) -> SimResult<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let begin = self.pending.iter().map(|e| e.time_ms).min().unwrap_or(0);
        self.pending.sort_by_key(|e| e.time_ms);
        // Window up to the horizon, not just to the last event: FV only extends the control plan
        // rebuild for Steer/Accelerate/Brake up to the next event of the same action. Digital
        // steering (SteerLeft/SteerRight) took effect only in the first tick with a narrow window
        // (found with the test live_inputs_replay_bit_exactly).
        // Live there are no future events, so the wide window deletes nothing.
        let end = i64::from(self.horizon_ms);
        let t = Instant::now();
        let result = self.sandbox.replace_input_window(i64::from(begin), end, &self.pending);
        self.stats.input_updates += 1;
        self.stats.input_busy += t.elapsed();
        self.pending.clear();
        result
    }

    /// In live mode keeps the horizon at least `needed_ticks` ahead of the current time.
    fn ensure_live_horizon(&mut self, needed_ticks: u32) -> SimResult<()> {
        let need = self.state.time_ms + u64::from(needed_ticks) * u64::from(TICK_MS);
        if need + u64::from(LIVE_HORIZON_MARGIN_MS) <= u64::from(self.horizon_ms) {
            return Ok(());
        }
        let mut target = u64::from(self.horizon_ms);
        while target < need + u64::from(LIVE_HORIZON_MARGIN_MS) {
            target += u64::from(LIVE_HORIZON_CHUNK_MS);
        }
        let target = target.min(u64::from(LIVE_HORIZON_MAX_MS)) as u32;
        if target != self.horizon_ms {
            let t = Instant::now();
            self.sandbox.set_horizon(target)?;
            self.stats.input_busy += t.elapsed();
            self.horizon_ms = target;
        }
        Ok(())
    }

    /// Re-issues the held inputs after a respawn if the re-issue tick is computed in this step, with
    /// the inputs held now. Events already queued for that time win.
    fn queue_reissue(&mut self, ticks: u32) {
        let Some(at) = self.reissue_at else { return };
        let last = self.state.time_ms + u64::from(ticks) * u64::from(TICK_MS);
        if u64::try_from(at).unwrap_or(0) > last {
            return;
        }
        self.reissue_at = None;
        let h = self.held;
        let mut events: Vec<FvInputEvent> = [
            (h.accelerate, sys::FV_ACTION_ACCELERATE),
            (h.brake, sys::FV_ACTION_BRAKE),
            (h.left, sys::FV_ACTION_STEER_LEFT),
            (h.right, sys::FV_ACTION_STEER_RIGHT),
        ]
        .into_iter()
        .filter(|&(on, _)| on)
        .map(|(_, code)| switch_event(at, code, true))
        .collect();
        if h.steer != 0 {
            events.push(analog_event(at, sys::FV_ACTION_STEER, h.steer));
        }
        for e in events {
            if !self.pending.iter().any(|p| p.action == e.action && p.time_ms == at) {
                self.pending.push(e);
            }
        }
    }

    fn queue(&mut self, event: FvInputEvent) {
        // The last input wins per action and timestamp.
        self.pending.retain(|e| !(e.action == event.action && e.time_ms == event.time_ms));
        self.pending.push(event);
    }

    fn next_event_time(&self) -> SimResult<i32> {
        i32::try_from(self.state.time_ms + u64::from(TICK_MS))
            .map_err(|_| SimError("race time outside the input range".into()))
    }
}

/// Finish time as the game displays it (tick timestamp, multiple of 10 ms).
///
/// FV delivers a subtick estimate in `(T, T + 10 ms]`, where `T` is the timestamp of the tick
/// in which the game registers the finish (docs/finish-time-approximation.md in FV).
fn game_finish_time_ms(s: &FvStateView) -> Option<u32> {
    if s.has_finish_estimate != 0 && s.finish_upper_ns > 0 {
        let tick_ns = u64::from(TICK_MS) * 1_000_000;
        let tick = (s.finish_upper_ns - 1) / tick_ns;
        return u32::try_from(tick * u64::from(TICK_MS)).ok();
    }
    (s.has_finish_time != 0).then_some(s.finish_time_ms)
}

fn switch_event(time_ms: i32, action: u8, pressed: bool) -> FvInputEvent {
    FvInputEvent {
        time_ms,
        action,
        kind: sys::FV_VALUE_SWITCH,
        switch_state: if pressed { sys::FV_SWITCH_PRESSED } else { sys::FV_SWITCH_RELEASED },
        reserved: 0,
        analog: 0,
    }
}

fn analog_event(time_ms: i32, action: u8, value: i32) -> FvInputEvent {
    FvInputEvent { time_ms, action, kind: sys::FV_VALUE_ANALOG, switch_state: 0, reserved: 0, analog: value }
}

impl Simulation for ForeverSimulation {
    fn render_scene(&self) -> SimResult<RenderScene> {
        let handle = self.sandbox.render_scene()?;
        let counts = handle.counts();
        let mut meshes = Vec::with_capacity(counts.meshes);
        for i in 0..counts.meshes {
            let m = handle.mesh(i)?;
            meshes.push(Mesh {
                vertices: m
                    .vertices
                    .iter()
                    .map(|v| Vertex { position: v.position, normal: v.normal, color: v.color, uv0: v.uv0 })
                    .collect(),
                indices: m.indices.to_vec(),
            });
        }
        let mut materials = Vec::with_capacity(counts.materials);
        for i in 0..counts.materials {
            let m = handle.material(i)?;
            materials.push(Material {
                source_path: m.source_path,
                bitmap_paths: m.bitmap_paths,
                surface_id: m.surface_material_id,
                water: m.water,
            });
        }
        let mut instances = Vec::with_capacity(counts.instances);
        for i in 0..counts.instances {
            let v = handle.instance(i)?;
            let [bx, by, bz, t] = [v.basis_x, v.basis_y, v.basis_z, v.translation];
            let material_path = materials.get(v.material_index as usize).map_or("", |m| m.source_path.as_str());
            instances.push(Instance {
                mesh: v.mesh_index,
                material: v.material_index,
                transform: [
                    [bx[0], bx[1], bx[2], 0.0],
                    [by[0], by[1], by[2], 0.0],
                    [bz[0], bz[1], bz[2], 0.0],
                    [t[0], t[1], t[2], 1.0],
                ],
                layer: if v.render_layer == 1 || is_sky_dome(v.purpose, material_path) {
                    RenderLayer::Background
                } else {
                    RenderLayer::World
                },
                visible: v.visible != 0 && !hidden_in_race(v.purpose, material_path),
                lod_level: v.lod_level,
                lod_far_distance: v.lod_far_distance,
            });
        }
        let mut scene = RenderScene { map_name: self.sandbox.map_name()?, meshes, materials, instances };
        if let Some(a) = &self.addition {
            a.add_to(&mut scene);
        }
        Ok(scene)
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let ticks = ticks.min(u32::try_from(self.remaining_ticks()).unwrap_or(u32::MAX));
        if ticks == 0 {
            // Timeline over: pending inputs lapse, the state stays.
            self.pending.clear();
            self.reissue_at = None;
            return Ok(self.snapshot_of(&self.state));
        }
        if self.mode == Mode::Live {
            self.ensure_live_horizon(ticks)?;
            self.queue_reissue(ticks);
            self.flush_pending()?;
        }
        // One tick at a time: cameras and wheels need every state. FV results are bit-identical
        // either way (tests).
        for _ in 0..ticks {
            let t = Instant::now();
            let state = self.sandbox.advance(1)?;
            self.stats.busy += t.elapsed();
            self.stats.ticks += 1;
            self.state = state;
            self.note_overtime();
            let ground = if self.lifts.is_empty() { None } else { self.lift_under().and_then(|i| self.lifts.get(i).copied()) };
            self.wheels.tick(&self.state, ground.unwrap_or_default(), self.wheel_setup.as_ref());
            self.read_suspension();
            if let Some(rig) = self.cameras.as_mut() {
                self.camera_poses = rig.update(&self.state)?;
            }
        }
        Ok(self.snapshot_of(&self.state))
    }

    fn snapshot(&self) -> SimResult<SimSnapshot> {
        Ok(self.snapshot_of(&self.state))
    }

    fn push_input(&mut self, input: Input) -> SimResult<()> {
        if self.mode != Mode::Live {
            return Ok(());
        }
        let t = self.next_event_time()?;
        match input {
            Input::Switch { action, pressed } => {
                let (code, held) = match action {
                    InputAction::Accelerate => (sys::FV_ACTION_ACCELERATE, &mut self.held.accelerate),
                    InputAction::Brake => (sys::FV_ACTION_BRAKE, &mut self.held.brake),
                    InputAction::SteerLeft => (sys::FV_ACTION_STEER_LEFT, &mut self.held.left),
                    InputAction::SteerRight => (sys::FV_ACTION_STEER_RIGHT, &mut self.held.right),
                    InputAction::Respawn => {
                        if !pressed {
                            return Ok(());
                        }
                        self.queue(switch_event(t, sys::FV_ACTION_RESPAWN, true));
                        // As in ForeverTAS: set held inputs again after the respawn.
                        self.reissue_at = Some(t + TICK_MS as i32);
                        return Ok(());
                    }
                };
                *held = pressed;
                self.queue(switch_event(t, code, pressed));
            }
            Input::Steer(value) => {
                if !value.is_finite() {
                    return Err(SimError(format!("invalid steering value {value}")));
                }
                let scaled = (value.clamp(-1.0, 1.0) * sys::FV_ANALOG_SCALE as f32).round() as i32;
                self.held.steer = scaled;
                self.queue(analog_event(t, sys::FV_ACTION_STEER, scaled));
            }
        }
        Ok(())
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.pending.clear();
        self.reissue_at = None;
        self.held = HeldInputs::default();
        let state = self.sandbox.restore(&self.start)?;
        self.state = state;
        self.overtime.reset();
        if self.mode == Mode::Live && self.horizon_ms != LIVE_HORIZON_CHUNK_MS {
            // Back to the small horizon so inputs are cheap again.
            self.state = self.sandbox.set_horizon(LIVE_HORIZON_CHUNK_MS)?;
            self.horizon_ms = LIVE_HORIZON_CHUNK_MS;
        }
        self.reset_visuals()?;
        Ok(self.snapshot_of(&self.state))
    }

    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        let handle = self.sandbox.render_scene()?;
        let mut names = (0..handle.counts().instances).map(|i| handle.instance_provenance(i).map(|(block, _)| block)).collect::<SimResult<Vec<_>>>()?;
        names.resize(names.len() + self.addition.as_ref().map_or(0, |a| a.scene.instances.len()), String::new());
        Ok(Some(names))
    }

    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        let handle = self.sandbox.render_scene()?;
        let counts = handle.counts();
        let mut mesh_uv1 = Vec::with_capacity(counts.meshes);
        let mut mesh_uv_sets = Vec::with_capacity(counts.meshes);
        for i in 0..counts.meshes {
            let m = handle.mesh(i)?;
            mesh_uv1.push((m.raw.has_uv1 != 0).then(|| m.vertices.iter().map(|v| v.uv1).collect()));
            mesh_uv_sets.push(handle.mesh_uv_sets(i)?.into_iter().map(<[_]>::to_vec).collect());
        }
        let corpora = (0..handle.corpus_count())
            .map(|i| {
                let (c, solid_path) = handle.corpus(i)?;
                Ok(LightmapCorpus {
                    center: c.center,
                    half_extents: c.half_extents,
                    tile_count_u: (c.tile_count_known != 0).then_some(c.tile_count_u),
                    outside: c.outside != 0,
                    has_lightmap: c.has_lightmap != 0,
                    solid_path,
                })
            })
            .collect::<SimResult<Vec<_>>>()?;
        let instance_corpus = if corpora.is_empty() {
            Vec::new()
        } else {
            (0..counts.instances).map(|i| handle.instance_corpus(i)).collect::<SimResult<Vec<_>>>()?
        };
        let sprites = (0..handle.sprite_count())
            .map(|i| {
                let (v, vertices, block_name) = handle.sprite(i)?;
                let [bx, by, bz, t] = [v.basis_x, v.basis_y, v.basis_z, v.translation];
                Ok(SpriteBatch {
                    material: v.material_index,
                    transform: [
                        [bx[0], bx[1], bx[2], 0.0],
                        [by[0], by[1], by[2], 0.0],
                        [bz[0], bz[1], bz[2], 0.0],
                        [t[0], t[1], t[2], 1.0],
                    ],
                    visible: v.visible != 0,
                    casts_shadows: v.casts_shadows != 0,
                    lod_level: v.lod_level,
                    lod_far_distance: v.lod_far_distance,
                    atlas_columns: v.atlas_columns,
                    atlas_rows: v.atlas_rows,
                    flags: v.flags,
                    scale: v.scale,
                    block_name,
                    sprites: vertices
                        .iter()
                        .map(|s| Sprite {
                            position: s.position,
                            size: s.size,
                            frame: s.frame,
                            extra: s.extra,
                            color: s.color,
                        })
                        .collect(),
                })
            })
            .collect::<SimResult<Vec<_>>>()?;
        let linked_solids = (0..handle.linked_solid_count())
            .map(|i| {
                let (v, solid_path, name, block_name) = handle.linked_solid(i)?;
                let [bx, by, bz, t] = [v.basis_x, v.basis_y, v.basis_z, v.translation];
                Ok(LinkedSolid {
                    solid_path,
                    name,
                    block_name,
                    transform: [
                        [bx[0], bx[1], bx[2], 0.0],
                        [by[0], by[1], by[2], 0.0],
                        [bz[0], bz[1], bz[2], 0.0],
                        [t[0], t[1], t[2], 1.0],
                    ],
                })
            })
            .collect::<SimResult<Vec<_>>>()?;
        let triggers = handle.triggers()?.into_iter().map(|(v, triangles, block_name)| RaceTrigger {
            role: match v.role {
                sys::FV_ROLE_START => RaceRole::Start,
                sys::FV_ROLE_FINISH => RaceRole::Finish,
                sys::FV_ROLE_CHECKPOINT => RaceRole::Checkpoint,
                sys::FV_ROLE_START_FINISH => RaceRole::StartFinish,
                _ => RaceRole::None,
            },
            block_name,
            triangles,
            spawn: (v.has_spawn != 0).then_some([v.spawn_basis_x, v.spawn_basis_y, v.spawn_basis_z, v.spawn_translation]),
        });
        let triggers = triggers.collect();
        let mut diagnostics = Vec::with_capacity(counts.diagnostics);
        for i in 0..counts.diagnostics {
            let (code, message) = handle.diagnostic(i)?;
            let code = match code {
                0 => RenderDiagnosticCode::MissingUv,
                1 => RenderDiagnosticCode::MissingNormal,
                2 => RenderDiagnosticCode::MissingTangent,
                3 => RenderDiagnosticCode::MissingMaterial,
                4 => RenderDiagnosticCode::UnsupportedVisual,
                5 => RenderDiagnosticCode::InvalidTopology,
                6 => RenderDiagnosticCode::CollisionOnlyObjectSkipped,
                other => RenderDiagnosticCode::Other(other),
            };
            diagnostics.push(RenderDiagnostic { code, message });
        }
        let mut extras = RenderSceneExtras { mesh_uv1, diagnostics, instance_corpus, corpora, mesh_uv_sets, sprites, linked_solids, triggers };
        if let Some(a) = &self.addition {
            if a.needs_scene() {
                self.render_scene()?;
            }
            a.add_to_extras(&mut extras);
        }
        Ok(Some(extras))
    }

    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.vehicle.as_ref().map(visuals::read_car_model).transpose()
    }

    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.wheel_setup.as_ref().map(|s| self.wheels.states(s))
    }

    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        let c = &self.state.car;
        Some(std::array::from_fn(|i| (c.wheel_surface[i], c.wheel_sliding[i] != 0)))
    }

    fn turbo_type(&self) -> Option<u8> {
        Some(self.state.car.turbo_type.min(2) as u8)
    }

    fn body_tilt(&self) -> Option<BodyTilt> {
        self.wheels.damper().map(|d| BodyTilt { side: d.body_side_spring, forward: d.body_forward_spring, turbo: self.wheels.turbo })
    }

    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.wheels.damper().map(|d| std::array::from_fn(|i| WheelSlip { ratio: d.slip_ratio[i], speed: d.slip_speed[i] }))
    }

    fn motion(&self) -> Option<CarMotion> {
        let car = &self.state.car;
        Some(CarMotion {
            position: car.position,
            rotation: car.rotation,
            velocity: car.linear_speed,
            angular_velocity: car.angular_speed,
        })
    }

    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        let before = self.state.car.position;
        self.state = self.sandbox.set_motion(&sys::FvBodyMotion {
            position: motion.position,
            rotation: motion.rotation,
            linear_speed: motion.velocity,
            angular_speed: motion.angular_velocity,
        })?;
        let moved: f32 = (0..3).map(|i| (motion.position[i] - before[i]).powi(2)).sum();
        if moved > CAMERA_CUT_DISTANCE_M * CAMERA_CUT_DISTANCE_M {
            if let Some(rig) = self.cameras.as_mut() {
                rig.reset(&self.state)?;
                self.camera_poses = rig.update(&self.state)?;
            }
        }
        Ok(())
    }

    fn car_body(&self) -> Option<CarBody> {
        let b = &self.body;
        Some(CarBody {
            mass: b.mass,
            inverse_inertia: b.inverse_inertia,
            center_of_mass: b.center_of_mass,
            max_angular_speed: b.max_angular_speed,
        })
    }

    fn set_portals(&mut self, portals: &[PortalHole]) -> bool {
        let raw: Vec<_> = portals
            .iter()
            .map(|p| sys::FvPortal { center: p.center, right: p.right, up: p.up, normal: p.normal, half: p.half, open: u32::from(p.open) })
            .collect();
        let done = self.sandbox.set_portals(&raw).unwrap_or_else(|e| {
            eprintln!("{e}");
            false
        });
        self.has_portals = done && !raw.is_empty();
        done
    }

    fn set_lifts(&mut self, lifts: &[LiftBox]) -> bool {
        let raw: Vec<_> = lifts.iter().map(|l| sys::FvLift { center: l.center, forward: l.forward, half: l.half, velocity: l.velocity, surface: LIFT_SURFACE }).collect();
        let done = self.sandbox.set_lifts(&raw).unwrap_or_else(|e| {
            eprintln!("{e}");
            false
        });
        self.lifts = if done { lifts.iter().map(|l| l.velocity).collect() } else { Vec::new() };
        done
    }

    fn portal_inside(&self) -> Option<usize> {
        if self.has_portals { self.sandbox.portal_inside() } else { None }
    }

    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        visuals::camera_profiles(which).iter().find_map(|&p| visuals::camera_pose(&self.camera_poses[p]))
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Hamilton product `a * b`, quaternions as `[x, y, z, w]`.
pub fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// Rotates `v` by the unit quaternion `q` (`[x, y, z, w]`).
pub fn quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [qx, qy, qz, qw] = q;
    let u = [qx, qy, qz];
    let t = cross(u, v).map(|c| 2.0 * c);
    let ut = cross(u, t);
    [v[0] + qw * t[0] + ut[0], v[1] + qw * t[1] + ut[1], v[2] + qw * t[2] + ut[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Turbo type 2 is the roulette. A recorded run carries the type without the factor: nothing to announce.
fn car_notice(car: &sys::FvCarState) -> Option<CarNotice> {
    if car.free_wheeling != 0 {
        return Some(CarNotice::FreeWheeling);
    }
    (car.turbo_type == 2 && car.turbo_boost_factor >= 1.0).then(|| CarNotice::Roulette { percent: (car.turbo_boost_factor * 100.0) as u16 })
}

#[cfg(test)]
mod tests {
    use super::{CarNotice, car_notice, hidden_in_race, is_sky_dome, sys};

    #[test]
    fn roulette_and_free_wheeling_are_announced() {
        let car = |turbo_type, turbo_boost_factor, free_wheeling| sys::FvCarState { turbo_type, turbo_boost_factor, free_wheeling, ..Default::default() };
        assert_eq!(car_notice(&car(2, 1.5, 0)), Some(CarNotice::Roulette { percent: 150 }));
        assert_eq!(car_notice(&car(2, 1.5, 1)), Some(CarNotice::FreeWheeling));
        assert_eq!(car_notice(&car(1, 1.0, 0)), None, "a plain turbo says nothing");
        assert_eq!(car_notice(&car(2, 0.0, 0)), None);
    }

    #[test]
    fn environment_sky_domes_are_background() {
        assert!(is_sky_dome(9, r"Island\Media\Material\IslandSky.Material.Gbx"));
        assert!(is_sky_dome(0, r"Speed\Media\Material\SpeedSky.Material.Gbx"));
        assert!(!is_sky_dome(1, r"Speed\Media\Material\SpeedSky.Material.Gbx"));
        assert!(!is_sky_dome(9, r"Island\Media\Material\IslandWarpSea.Material.Gbx"));
        assert!(!is_sky_dome(10, r"Stadium\Media\Material\StadiumWarpStands.Material.Gbx"));
    }

    #[test]
    fn editor_helpers_are_hidden() {
        assert!(hidden_in_race(4, r"Techno\Media\Material\EditorHelpers.Material.Gbx"));
        assert!(hidden_in_race(4, ""));
        assert!(hidden_in_race(5, r"Techno\Media\Material\EditorHelpers.Material.Gbx"));
        assert!(hidden_in_race(1, "techno/media/material/editorhelpers.material.gbx"));
    }

    #[test]
    fn race_geometry_stays_visible() {
        assert!(!hidden_in_race(1, r"Stadium\Media\Material\StadiumStartSign.Material.Gbx"));
        assert!(!hidden_in_race(5, r"Stadium\Media\Material\StadiumRoadRace.Material.Gbx"));
        assert!(!hidden_in_race(10, r"Stadium\Media\Material\StadiumWarpStands2.Material.Gbx"));
    }
}
