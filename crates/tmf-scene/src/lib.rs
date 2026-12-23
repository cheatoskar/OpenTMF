//! Interface between physics and renderer.
//!
//! `tmf-physics` (ForeverValidator binding) implements [`Simulation`],
//! `tmf-client` (window, renderer, input) consumes it. Plain data, no dependencies.
//!
//! Coordinates: unchanged from the game/ForeverValidator (Y up, metres).
//! Quaternions as `[x, y, z, w]`. Matrices column-major (`m[column][row]`), as in glam/wgpu.

/// Physics tick of the game: 100 ticks per second.
pub const TICK_MS: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub uv0: [f32; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Material {
    /// Path of the material in the packs (for later textures/shaders).
    pub source_path: String,
    /// Texture paths according to the material (not yet decoded).
    pub bitmap_paths: Vec<String>,
    /// Physics surface ID (asphalt, grass, dirt …); usable as a colour key.
    pub surface_id: u8,
    pub water: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLayer {
    World,
    Background,
}

#[derive(Clone, Debug)]
pub struct Instance {
    pub mesh: u32,
    pub material: u32,
    /// World transform, column-major 4x4.
    pub transform: [[f32; 4]; 4],
    pub layer: RenderLayer,
    pub visible: bool,
    /// LOD level according to the game (0 = highest); 0.0 for `lod_far_distance` = unlimited.
    pub lod_level: u32,
    pub lod_far_distance: f32,
}

/// Static track: read once after loading, unchanged afterwards.
#[derive(Clone, Debug, Default)]
pub struct RenderScene {
    pub map_name: String,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub instances: Vec<Instance>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarState {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub linear_velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    /// Signed speed in m/s.
    pub signed_speed: f32,
    pub gear: i32,
    pub rpm: f32,
    pub wheel_contact: [bool; 4],
}

/// Collision bodies of the car (placeholder graphics while there is no car model).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ellipsoid {
    pub center: [f32; 3],
    pub radii: [f32; 3],
    pub rotation: [f32; 4],
}

/// State after a completed tick; the renderer interpolates between two of them.
#[derive(Clone, Debug, Default)]
pub struct SimSnapshot {
    pub tick: u64,
    /// Race time in ms (negative during the countdown is not representable: then 0).
    pub race_time_ms: u64,
    pub car: CarState,
    pub car_ellipsoids: Vec<Ellipsoid>,
    pub checkpoints_collected: u32,
    pub checkpoints_total: u32,
    pub finish_time_ms: Option<u32>,
    pub race_completed: bool,
    /// Laps completed so far; only meaningful on multi-lap tracks (see `laps_total`).
    pub laps_completed: u32,
    /// Laps the race needs; 0 when the source does not know (mock simulations).
    pub laps_total: u32,
    /// Respawns to the last checkpoint since the start of the attempt.
    pub respawn_count: u32,
    /// Stunt points; `None` when the simulation does not compute them.
    pub stunts_score: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputAction {
    Accelerate,
    Brake,
    SteerLeft,
    SteerRight,
    Respawn,
}

/// Live input. Applies from the next tick that `Simulation::step` computes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Switch { action: InputAction, pressed: bool },
    /// Analogue steering, -1.0 (left) to 1.0 (right).
    Steer(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Play back the recorded inputs of the replay.
    Replay,
    /// Track of the replay, inputs live from the player.
    Live,
}

#[derive(Debug)]
pub struct SimError(pub String);

impl std::fmt::Display for SimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SimError {}

pub type SimResult<T> = Result<T, SimError>;

/// Rigid motion of the car body in world space (right-handed, metres, `[x, y, z, w]`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarMotion {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// Radians per second.
    pub angular_velocity: [f32; 3],
}

/// Mass properties of the car body in car axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarBody {
    pub mass: f32,
    /// Diagonal of the inverse inertia about the centre of mass.
    pub inverse_inertia: [f32; 3],
    pub center_of_mass: [f32; 3],
    /// Radians per second, 0 = no limit.
    pub max_angular_speed: f32,
}

/// Deterministic simulation of a track. Runs on its own thread
/// (hence `Send`); the renderer only receives `SimSnapshot`s.
pub trait Simulation: Send {
    fn render_scene(&self) -> SimResult<RenderScene>;
    fn mode(&self) -> Mode;
    /// Computes `ticks` physics ticks (10 ms each) and returns the state afterwards.
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot>;
    fn snapshot(&self) -> SimResult<SimSnapshot>;
    /// Effective only in `Live` mode.
    fn push_input(&mut self, input: Input) -> SimResult<()>;
    /// Back to the start (replay from the beginning or a new live attempt).
    fn restart(&mut self) -> SimResult<SimSnapshot>;
    /// Goes to a tick of a recorded run, forwards or back. `Ok(None)`: not possible.
    fn seek(&mut self, _tick: u64) -> SimResult<Option<SimSnapshot>> {
        Ok(None)
    }

    /// Visible car model of the loaded replay; read once after loading. `Ok(None)`: not available.
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        Ok(None)
    }

    /// Wheel poses after the last computed tick, order [`WHEEL_NAMES`].
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        None
    }

    /// Ground under each wheel after the last computed tick, order [`WHEEL_NAMES`]:
    /// (`EPlugSurfaceMaterialId`, sliding); the surface may be `u16::MAX` without contact. For
    /// effects (marks, smoke); `None` when the simulation does not know.
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        None
    }

    /// Lateral slip per wheel after the last computed tick, order [`WHEEL_NAMES`], see [`WheelSlip`];
    /// `None` when the simulation does not know.
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        None
    }

    /// Feedback springs that tilt the body in the game, see [`BodyTilt`]; `None` when the simulation does not know.
    fn body_tilt(&self) -> Option<BodyTilt> {
        None
    }

    /// Turbo boost after the last computed tick: 0 inactive, 1 turbo, 2 turbo2 (roulette); `None` when the
    /// simulation does not know. A change of the value is what makes the original play the turbo sound.
    fn turbo_type(&self) -> Option<u8> {
        None
    }

    /// Race camera pose after the last computed tick; `None` if the car has no such camera.
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        let _ = which;
        None
    }

    /// Data that [`RenderScene`] cannot carry without changing its fields; read once.
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        Ok(None)
    }

    /// Block info name per render instance (index as in [`RenderScene::instances`], "" for geometry that is
    /// not from a block); read once. Lets the host put block skins on the right instances. `Ok(None)`: not known.
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        Ok(None)
    }

    /// Body motion after the last computed tick; `None` when the simulation does not know.
    fn motion(&self) -> Option<CarMotion> {
        None
    }

    /// Replaces the body motion before the next tick (game modes: portals, collisions, items). The run no longer
    /// matches the original physics from then on, so its time must not count as a record.
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        let _ = motion;
        Err(SimError("this simulation cannot move the car".into()))
    }

    /// Mass and inertia behind [`Self::motion`] (its velocity is that of the centre of mass); `None`: not known.
    fn car_body(&self) -> Option<CarBody> {
        None
    }
}

/// Skin picture of a placed block shown on one render instance. `path` as the map stores it
/// (`Skins\Any\Advertisement\SignUp.bik`); it replaces the material's `Advert` bitmap on that instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceSkin {
    pub instance: u32,
    pub path: String,
}

/// Indices match [`RenderScene`].
#[derive(Clone, Debug, Default)]
pub struct RenderSceneExtras {
    /// Second UV set per mesh (usually lightmap coordinates), `None` if the mesh has none.
    pub mesh_uv1: Vec<Option<Vec<[f32; 2]>>>,
    pub diagnostics: Vec<RenderDiagnostic>,
    /// Lightmap corpus per instance (index into `corpora`); empty if the source has no corpus data.
    pub instance_corpus: Vec<Option<u32>>,
    pub corpora: Vec<LightmapCorpus>,
    /// Every texture coordinate set per mesh, `[mesh][set][vertex]` (set n = TEXCOORDn); missing sets
    /// are empty. The lightmap UV is one of them, which one depends on the shader.
    pub mesh_uv_sets: Vec<Vec<Vec<[f32; 2]>>>,
    /// Sprite visuals (`CPlugVisualSprite`, e.g. the leaves of the Rally trees); the solid path of the
    /// game draws them as camera-facing squares. `RenderScene::instances` has none of them.
    pub sprites: Vec<SpriteBatch>,
    /// Mobils linked into a block's main mobil (`CSceneObjectLink`, e.g. the Rally windmill blades) that the
    /// source does not draw; `RenderScene::instances` has none of them.
    pub linked_solids: Vec<LinkedSolid>,
    /// Bodies of the checkpoints, finishes and multi-lap blocks; empty if the source does not know them.
    pub triggers: Vec<RaceTrigger>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RaceRole {
    Start,
    Finish,
    Checkpoint,
    /// Start and finish in one, of a multi-lap track.
    StartFinish,
    #[default]
    None,
}

/// What a car has to touch for a checkpoint or the finish.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RaceTrigger {
    pub role: RaceRole,
    pub block_name: String,
    /// In the world.
    pub triangles: Vec<[[f32; 3]; 3]>,
    /// Where the block puts a car back: directions of its left, up and forward, and its place.
    pub spawn: Option<[[f32; 3]; 4]>,
}

/// One linked mobil: the solid to load and where it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkedSolid {
    /// Pack path of the solid (plain or hashed as the block info names it); may be empty.
    pub solid_path: String,
    /// Id of the linked scene object; may be empty.
    pub name: String,
    /// Block info id of the block whose main mobil holds the link.
    pub block_name: String,
    /// Link location times block placement, column-major like `Instance::transform`. With the ForeverValidator
    /// source the link location is identity except for race triggers (see `fv_shim.h`, linked mobils), so this is
    /// the block placement and the link offset from the block info is still to be applied.
    pub transform: [[f32; 4]; 4],
}

/// Billboards that share one placement and one material (one `CPlugVisualSprite` of a tree).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpriteBatch {
    /// Index into `RenderScene::materials`.
    pub material: u32,
    /// Placement of the batch (batch-local to world), column-major like `Instance::transform`.
    pub transform: [[f32; 4]; 4],
    pub visible: bool,
    pub casts_shadows: bool,
    /// LOD as for `Instance` (0.0 = no upper limit).
    pub lod_level: u32,
    pub lod_far_distance: f32,
    /// Atlas grid of the material texture; frame `f` is column `f % atlas_columns`, row
    /// `f / atlas_columns`; columns count from the left, rows from the bottom
    /// (as in the original).
    pub atlas_columns: u32,
    pub atlas_rows: u32,
    /// Raw words 0 and 2 of the sprite parameter chunk (0x41 or 0xC1, and 1.0 in the stock packs).
    pub flags: u32,
    pub scale: f32,
    pub block_name: String,
    pub sprites: Vec<Sprite>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    /// Centre in batch-local coordinates, metres.
    pub position: [f32; 3],
    /// Edge length of the square in metres.
    pub size: f32,
    pub frame: u32,
    /// 1.0 in every stock sprite; meaning unknown.
    pub extra: f32,
    /// BGRA, 0xFFFFFFFF in every stock sprite.
    pub color: u32,
}

/// One placed static solid as TM's lightmap packer sees it (CHmsCorpus).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightmapCorpus {
    /// World AABB of the root tree.
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    /// Atlas cells in a row (`PreLightGenTileCountU`); `None` if unreadable.
    pub tile_count_u: Option<u32>,
    /// Stadium shell (scene object "Warp"), gets the fixed outside rect.
    pub outside: bool,
    /// A material of the corpus uses the baked lightmap (shader flag 0x1000).
    pub has_lightmap: bool,
    pub solid_path: String,
}

/// Mirrors ForeverValidator's `PhysicsSandboxRenderDiagnosticCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderDiagnosticCode {
    MissingUv,
    MissingNormal,
    MissingTangent,
    /// The instance gets an empty material (no path, no bitmaps).
    MissingMaterial,
    UnsupportedVisual,
    InvalidTopology,
    CollisionOnlyObjectSkipped,
    Other(u32),
}

#[derive(Clone, Debug)]
pub struct RenderDiagnostic {
    pub code: RenderDiagnosticCode,
    pub message: String,
}

// Composing the car (column-major, `A * B` applies B first):
//   car   = T(car.position) * R(car.rotation)
//   body part:   world = car * part.transform
//   wheel part i (w = wheels[i], s = wheel_states()[i]):
//     wheel = T(w.pivot + [0, s.suspension, 0]) * R_y(s.steer) * R_x(if part.spins { s.spin } else { 0 })
//     world = car * wheel * part.transform
//   tilted body part (Simulation::body_tilt() = t): world = car * T(p) * Rx(t.forward) * Rz(t.side) * T(-p) * part.transform
//     with p = CarModel::body_pivot
// Car axes: +X left, +Y up, +Z forward. R_y(+) turns +Z towards +X (left), R_x(+) turns +Y towards +Z
// (rolling forward).

/// Wheel order used by [`CarModel::wheels`], [`Simulation::wheel_states`] and [`CarState::wheel_contact`].
pub const WHEEL_NAMES: [&str; 4] = ["FL", "FR", "RR", "RL"];

/// Visible car in car-local coordinates.
#[derive(Clone, Debug, Default)]
pub struct CarModel {
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub parts: Vec<CarPart>,
    pub wheels: [CarWheel; 4],
    pub mesh_uv1: Vec<Option<Vec<[f32; 2]>>>,
    /// Origin of the "<lod>Body" node in car space (the tilt pivot); zero when the model has no such node.
    pub body_pivot: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct CarPart {
    pub mesh: u32,
    pub material: u32,
    /// `None`: `transform` is part -> car. `Some(i)`: part -> pivot of wheel `i` (car axes).
    pub wheel: Option<u8>,
    /// Tyre/rim. Wheel parts with `false` (hub, guard) only steer and follow the suspension.
    pub spins: bool,
    pub transform: [[f32; 4]; 4],
    /// Hidden in the game (shadow projector, light helpers).
    pub visible: bool,
    /// Every level is complete; draw exactly one (0 = finest).
    pub lod_level: u32,
    /// 0.0 = not specified by the game.
    pub lod_far_distance: f32,
    /// Origin in the solid, e.g. "1Body" or "1FLWheel/Unassigned_1"; for a part that is the whole tree "1FLArmBot".
    pub name: String,
    /// Below the "<lod>Body" tree; tilted about [`CarModel::body_pivot`] by [`BodyTilt`].
    pub body: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarWheel {
    /// Wheel centre at rest, car-local.
    pub pivot: [f32; 3],
    /// Physics rolling radius in metres.
    pub radius: f32,
    pub front: bool,
}

/// Lateral slip of one wheel in the last tick; both values are 0 without ground contact.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelSlip {
    /// Requested side force / maximum static side force of the wheel: 1 = grip limit, above 1 the wheel
    /// slides (this is exactly when the `sliding` flag of [`Simulation::wheel_ground`] is set, apart from
    /// slides FV marks otherwise, e.g. a burnout). The maximum includes the damper modulation, so a hardly
    /// loaded wheel gets a huge ratio (C15 replay: median 0.4, p90 about 120, no upper bound): use it for
    /// "is it sliding" and for onset, not as a loudness.
    pub ratio: f32,
    /// Sideways speed of the contact patch in m/s (car velocity along the wheel's side axis, absolute); the
    /// quantity the requested side force is proportional to. Scale a skid sound's loudness with this.
    pub speed: f32,
}

/// The two feedback springs of `CSceneVehicleCar` after the last tick (clamped to +-1), named by the force axis
/// that drives them. The game's per-frame vehicle visual update rotates the body node by `Rz(state[10])` then
/// `Rx(state[9])` (radians, rest matrix in the car frame). `ComputeAsyncState` fills state[9] from the spring that
/// the z force drives and state[10] from the one the x force drives, so the lateral spring rolls
/// the body about Z and the longitudinal spring pitches it about X.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BodyTilt {
    /// Spring driven by the lateral (x) force; rolls about the car's Z axis.
    pub side: f32,
    /// Spring driven by the longitudinal (z) force; pitches about the car's X axis.
    pub forward: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelState {
    /// Radians in [0, 2π), increasing when rolling forward.
    pub spin: f32,
    /// Radians, positive = left.
    pub steer: f32,
    /// Metres along car +Y, positive = compressed; 0 while unknown.
    pub suspension: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RaceCamera {
    Close,
    Far,
    Cockpit,
}

/// World-space camera pose.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraPose {
    pub position: [f32; 3],
    /// Camera -> world; the camera looks along local +Z with +Y up.
    pub rotation: [f32; 4],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// The game's GmLensVal field of view; which axis it spans is unverified.
    pub fov_deg: f32,
    /// `None`: renderer default.
    pub near: Option<f32>,
    pub far: Option<f32>,
}
