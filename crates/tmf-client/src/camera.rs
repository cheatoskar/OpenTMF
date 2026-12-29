//! Cameras: the game's race cameras (poses from the simulation), our own chase camera and a free camera.
//!
//! Coordinate assumptions are collected here so they are easy to change:
//! * `CAR_FORWARD_LOCAL`: forward axis of the car in vehicle coordinates.
//! * `Handedness`: the physics delivers a right-handed system (Y up, car forward +Z, so "right" = -X); default, toggle with H.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use tmf_scene::{CameraPose, RaceCamera};

use crate::water::{Water, WaterCamera};

#[path = "replay_camera.rs"]
pub mod replay;
use replay::{ReplayRig, ReplayView};

pub const CAR_FORWARD_LOCAL: Vec3 = Vec3::Z;
pub const NEAR: f32 = 0.2;
/// The original uses an infinite far plane. Ours is finite for frustum culling but reaches past
/// the sky domes (~28 km) so the sea meets the horizon; the renderer uses reversed depth.
pub const FAR: f32 = 30_000.0;
/// Vertical field of view of both chase cameras (the game's FOV axis is vertical).
pub const FOV_Y_DEG: f32 = 75.0;
/// Internal camera: eye offset in vehicle coordinates, vertical FOV.
pub const INTERNAL_EYE_LOCAL: Vec3 = Vec3::new(0.0, 1.5, 0.7);
pub const INTERNAL_FOV_DEG: f32 = 80.0;

/// Camera 1 "Behind" (CtrlCamTmRace2), camera 2 "Close" (CtrlCamTmRace3), camera 3 internal; the
/// `RaceCamera` variant names of `tmf-scene` predate this naming.
pub const CAM1_BEHIND: RaceCamera = RaceCamera::Close;
pub const CAM2_CLOSE: RaceCamera = RaceCamera::Far;
pub const CAM3_INTERNAL: RaceCamera = RaceCamera::Cockpit;

/// Camera key of the free camera: the original adds the CGameControlCameraFree to the
/// player's camera set with key 7, the vehicle cameras with 1..3.
pub const FREE_CAMERA_KEY: u8 = 7;

/// View of camera key `n` (1..=9, 10 = key 0). Keys without a camera do nothing:
/// the original looks the key up in the camera set and returns
/// without switching when it is not found (so 4, 5, 6, 8, 9 and 0 change nothing).
pub fn view_for_key(n: u8) -> Option<CamMode> {
    match n {
        1..=3 => Some(CamMode::Race(race_camera_for_key(n))),
        FREE_CAMERA_KEY => Some(CamMode::Free),
        _ => None,
    }
}

/// Camera key `n` (1..=9, 10 = key 0) selects list entry n - 1, clamped to the last camera as in the game.
pub fn race_camera_for_key(n: u8) -> RaceCamera {
    match n {
        0 | 1 => CAM1_BEHIND,
        2 => CAM2_CLOSE,
        _ => CAM3_INTERNAL,
    }
}

/// Camera button of the replay viewer: slots 1..=3 are the race cameras (as the number keys),
/// then orbit, orbit following the heading, trackside.
pub const REPLAY_CAMERA_SLOTS: u8 = 6;

pub fn replay_camera_slot(n: u8) -> (CamMode, Option<ReplayView>) {
    match n {
        4 => (CamMode::Chase, Some(ReplayView::Orbit)),
        5 => (CamMode::Chase, Some(ReplayView::OrbitFollow)),
        6 => (CamMode::Chase, Some(ReplayView::Trackside)),
        n => (CamMode::Race(race_camera_for_key(n)), None),
    }
}

/// The game's internal camera: rigidly attached to the vehicle, no smoothing. ForeverValidator has none.
pub fn internal_pose(car_pos: Vec3, car_rot: Quat) -> CameraPose {
    let rot = car_rot.normalize();
    let eye = car_pos + rot * INTERNAL_EYE_LOCAL;
    CameraPose {
        position: eye.to_array(),
        rotation: rot.to_array(),
        forward: (rot * CAR_FORWARD_LOCAL).to_array(),
        up: (rot * Vec3::Y).to_array(),
        fov_deg: INTERNAL_FOV_DEG,
        near: Some(NEAR),
        far: None,
    }
}

/// Free camera (CGameControlCameraFree). The instance of a race is configured when the player is added; the class
/// defaults come from its constructor.
///
/// Acceleration (50 in a race): while any movement key is down the speed
/// grows by this per second; there is no upper limit.
pub const FREE_ACCEL: f32 = 50.0;
/// Speed set when the first movement key goes down after all were up (1.0 in a race). The
/// speed is reset to 0 when the last movement key is released.
pub const FREE_START_SPEED: f32 = 1.0;
/// Per frame factor on the velocity (0.5 in a race; the original multiplies it in every frame).
pub const FREE_DAMPING: f32 = 0.5;
/// Frame time at which the original's per frame damping is mapped to ours (draft: the original ran at the display
/// rate, which is not fixed; 60 Hz is an assumption). The steady speed does not depend on it.
pub const FREE_DAMPING_REF_DT: f32 = 1.0 / 60.0;
/// Rotation rate in rad/s (class default pi/2): scales the mouse deltas.
pub const FREE_TURN_RATE: f32 = std::f32::consts::FRAC_PI_2;
/// Speed notch (1..=15, default 5): the step is multiplied by 2^(notch - 5).
/// The original binds no key to the notch, so it stays at 5.
pub const FREE_SPEED_NOTCH: i32 = 5;
/// The mouse wheel changes the FOV by this many degrees per notch within [FREE_FOV_MIN, FREE_FOV_MAX]
/// (5, 10 and 100 degrees in the original).
pub const FREE_FOV_STEP: f32 = 5.0;
pub const FREE_FOV_MIN: f32 = 10.0;
pub const FREE_FOV_MAX: f32 = 100.0;
/// Velocity below this squared length is zeroed (1e-10 in the original).
const FREE_VEL_EPS2: f32 = 1e-10;
/// Pose the race's free camera is created with, once per player and race (analysis of the original executable,
/// Nations exe with its map analysis of the original executable): position (5 SQUARE_SIZE, 50 SQUARE_HEIGHT, 5 SQUARE_SIZE), the
/// collection's cell size, high above the corner of the map; angles +0x184 and +0x188 = pi/4, roll 0. The instance
/// keeps its pose while other cameras are shown (analysis of the original executable does not move it).
const FREE_SPAWN_CELLS: Vec3 = Vec3::new(5.0, 50.0, 5.0);
const FREE_SPAWN_YAW: f32 = std::f32::consts::FRAC_PI_4;
/// The original's RotateX(+pi/4) tilts the view down; our pitch is positive upwards.
const FREE_SPAWN_PITCH: f32 = -std::f32::consts::FRAC_PI_4;

/// Cursor capture of the free camera. The original reads the mouse deltas of the input port
/// and has no capture of its own; the relative motion needs one here
/// (draft). `wanted` is what the camera mode (or key M) asks for, `focused` the window state: the OS drops the
/// capture when the window loses focus or is minimised, so it has to be applied again on return.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrabState {
    wanted: bool,
    focused: bool,
    /// A menu over the race takes the pointer (race menu, result dialog).
    menu: bool,
}

impl GrabState {
    pub fn new(focused: bool) -> GrabState {
        GrabState { wanted: false, focused, menu: false }
    }

    /// Returns true when the state changed (the caller applies it).
    pub fn set_menu(&mut self, menu: bool) -> bool {
        std::mem::replace(&mut self.menu, menu) != menu
    }

    pub fn set_wanted(&mut self, wanted: bool) {
        self.wanted = wanted;
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// The cursor must be captured now.
    pub fn active(&self) -> bool {
        self.wanted && self.focused && !self.menu
    }
}

/// Default intro of a race without an intro clip (analysis of the original executable): one
/// CGameCtnMediaBlockCameraSimple of three keys: t = 0 the block editor's camera (analysis of the original executable;
/// races are loaded through the editor, so it is there also when started from the menus), t = 1.5 50 m above and
/// 100 m behind the end pose (look-at of (0, 50, -100) at (0, 0, 0), times the end pose), t = 3 the player's camera.
/// The editor camera at that moment is the one behind the loading screen: TMVS captures 005/006 (RallyA3) show it
/// at pitch 58.5 deg (analysis of the original executable: 1.0210 rad), 300 m from the centre of the start block's cell,
/// looking along the start direction, vertical FOV 60; a video of the original (StadiumA1) shows the same pose in
/// the first intro frame. The clip's FOV value 90 shows as a vertical 60 degrees (capture 007, s = 0.95 between
/// key 1 and key 2, FOV 74.27 -> key 1 at 60.1); the conversion itself is not read.
pub const INTRO_DURATION: f32 = 3.0;
pub const INTRO_OFFSET: Vec3 = Vec3::new(0.0, 50.0, -100.0);
pub const INTRO_FOV: f32 = 60.0;
pub const INTRO_START_PITCH: f32 = 1.0210;
pub const INTRO_START_DISTANCE: f32 = 300.0;
/// Block cell (m): the editor camera aims at the centre of the start block's cell.
const BLOCK_CELL: Vec3 = Vec3::new(32.0, 8.0, 32.0);

#[derive(Clone, Copy, Debug)]
struct IntroKey {
    t: f32,
    pos: Vec3,
    rot: Quat,
    fov: f32,
}

#[derive(Clone, Copy, Debug, Default)]
enum IntroState {
    #[default]
    Off,
    Armed,
    Playing { t: f32, keys: [IntroKey; 3] },
}

/// Key pose 1 of the default intro: the look-at pose in the frame of the end pose.
fn intro_mid_key(end_pos: Vec3, end_rot: Quat) -> (Vec3, Quat) {
    let fwd_local = (-INTRO_OFFSET).normalize();
    let up_local = (Vec3::Y - fwd_local * fwd_local.dot(Vec3::Y)).normalize();
    let right_local = fwd_local.cross(up_local);
    // Columns: local +X is the left side in our frame (right = forward x up is -X).
    let rot_local = Quat::from_mat3(&glam::Mat3::from_cols(-right_local, up_local, fwd_local));
    (end_pos + end_rot * INTRO_OFFSET, end_rot * rot_local)
}

/// Key pose 0 of the default intro: the editor camera over the start block (see [`INTRO_START_PITCH`]).
fn intro_start_key(car_pos: Vec3, car_rot: Quat) -> (Vec3, Quat) {
    let target = ((car_pos / BLOCK_CELL).floor() + Vec3::splat(0.5)) * BLOCK_CELL;
    let f = car_rot * CAR_FORWARD_LOCAL;
    let heading = Vec3::new(f.x, 0.0, f.z).try_normalize().unwrap_or(Vec3::Z);
    let (s, c) = INTRO_START_PITCH.sin_cos();
    let eye = target + (Vec3::Y * s - heading * c) * INTRO_START_DISTANCE;
    let fwd = (target - eye).normalize();
    let right = fwd.cross(Vec3::Y).normalize();
    // Columns as in `intro_mid_key`: local +X is the left side.
    (eye, Quat::from_mat3(&glam::Mat3::from_cols(-right, right.cross(fwd), fwd)))
}

/// Value of the clip at `t` (as `CGameCtnMediaBlockCameraSimple` evaluates it): between two keys the weight
/// w = (t - t0) / (t1 - t0) becomes s = (1 - cos(pi w)) / 2, clamped; pose and FOV are blended by s
/// (analysis of the original executable overwrites the blend coefficient with s before both).
fn intro_sample(keys: &[IntroKey; 3], t: f32) -> (Vec3, Quat, f32) {
    let t = t.clamp(keys[0].t, keys[2].t);
    let i = if t < keys[1].t { 0 } else { 1 };
    let (a, b) = (&keys[i], &keys[i + 1]);
    let w = ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0);
    let s = ((1.0 - (std::f32::consts::PI * w).cos()) * 0.5).clamp(0.0, 1.0);
    (a.pos.lerp(b.pos, s), a.rot.slerp(b.rot, s), a.fov * (1.0 - s) + b.fov * s)
}

/// Default finish clip, started when the player finishes. One
/// CameraSimple block of two keys: t = 0 the camera shown at the finish, t = 3
/// the same pose 4 m higher and moved by -7 along its view direction
/// (matrix line 2), same rotation and FOV. The main loop waits until it ends
/// before the result dialog opens.
pub const FINISH_CLIP_DURATION: f32 = 3.0;
pub const FINISH_CLIP_RISE: f32 = 4.0;
pub const FINISH_CLIP_BACK: f32 = 7.0;

#[derive(Clone, Copy, Debug)]
struct FinishClip {
    t: f32,
    from: Vec3,
    to: Vec3,
    rot: Quat,
    fov: f32,
}

impl FinishClip {
    fn new(pos: Vec3, rot: Quat, fov: f32) -> FinishClip {
        let to = pos + Vec3::Y * FINISH_CLIP_RISE - rot * CAR_FORWARD_LOCAL * FINISH_CLIP_BACK;
        FinishClip { t: 0.0, from: pos, to, rot, fov }
    }

    /// Eye position at clip time `t` (the CameraSimple ease of `intro_sample`; held after the last key).
    fn eye(&self, t: f32) -> Vec3 {
        let w = (t / FINISH_CLIP_DURATION).clamp(0.0, 1.0);
        let s = (1.0 - (std::f32::consts::PI * w).cos()) * 0.5;
        self.from.lerp(self.to, s)
    }
}

const CHASE_DISTANCE: f32 = 7.0;
/// Extra distance at top speed (metres): shows more track ahead when fast.
const CHASE_DISTANCE_SPEED_GAIN: f32 = 2.5;
const CHASE_HEIGHT: f32 = 2.4;
const CHASE_LOOK_HEIGHT: f32 = 1.0;
/// Higher = tighter heading follow (1/s). At 4/s a steering change is caught up after ~0.25 s while orientation jitter is still smoothed.
const CHASE_YAW_RATE: f32 = 4.0;
/// Height smoothing (1/s): bumps do not shake the camera, jumps and ramps are still followed.
const CHASE_Y_RATE: f32 = 7.0;
/// Smoothing of the distance over speed (1/s).
const CHASE_SPEED_RATE: f32 = 2.5;
/// Camera snaps along on a position jump (restart, respawn).
const CHASE_SNAP_DISTANCE: f32 = 25.0;
/// Speed (m/s) at which the distance reaches its maximum (300 km/h).
const CHASE_FULL_SPEED: f32 = 83.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handedness {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamMode {
    Chase,
    Free,
    Race(RaceCamera),
}

/// Keys 1/2/3 as in the game; `C` cycles through all views including our own chase camera.
pub fn next_view(mode: CamMode, has: impl Fn(RaceCamera) -> bool) -> CamMode {
    let order = [CamMode::Race(CAM1_BEHIND), CamMode::Race(CAM2_CLOSE), CamMode::Race(CAM3_INTERNAL), CamMode::Chase];
    let start = order.iter().position(|m| *m == mode).unwrap_or(order.len() - 1);
    (1..=order.len())
        .map(|k| order[(start + k) % order.len()])
        .find(|m| match m {
            CamMode::Race(c) => has(*c),
            _ => true,
        })
        .unwrap_or(CamMode::Chase)
}

/// Movement keys of the free camera: axes are -1, 0 or 1 (Accelerate/Brake = forward/back, steer = left/right,
/// camera up/down); `held` is true while any key of them is down (also when two opposite ones cancel).
#[derive(Clone, Copy, Debug, Default)]
pub struct FreeMove {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
    pub held: bool,
}

pub struct Camera {
    pub mode: CamMode,
    pub handed: Handedness,
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    chase_yaw: f32,
    chase_init: bool,
    chase_y: f32,
    chase_speed: f32,
    last_car: Vec3,
    pub fov_deg: f32,
    /// How much `fov_deg` magnifies because the player aims through it (`Sight::turn`).
    pub zoom: f32,
    pub near: f32,
    pub far: f32,
    race_view: Mat4,
    /// Free camera: roll in radians, speed (m/s) from the key ramp, velocity (m/s), speed notch, keys were down.
    pub roll: f32,
    free_speed: f32,
    free_vel: Vec3,
    free_notch: i32,
    free_moving: bool,
    /// Pose of the free camera while another camera is shown (position, yaw, pitch, roll); `None` = not used yet in this race.
    free_saved: Option<(Vec3, f32, f32, f32)>,
    intro: IntroState,
    finish: Option<FinishClip>,
    /// Replay camera shown in place of the chase camera (`CamMode::Chase`); cleared by other modes.
    pub replay_view: Option<ReplayView>,
    pub replay_rig: ReplayRig,
    /// Path point ahead of the car for the trackside view, set by the caller each frame when the
    /// replay's future is known (`replay::path_point_ahead`); consumed by `update_chase`.
    pub replay_ahead: Option<Vec3>,
    /// Race camera a playing clip shows in place of the chosen one, and whether a clip dictates the pose
    /// (`media::follow`).
    pub clip_view: Option<RaceCamera>,
    pub clip_shot: bool,
    /// The water of the loaded track.
    pub water: Arc<Water>,
    water_cam: WaterCamera,
}

pub fn yaw_pitch_to_dir(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(pitch.cos() * yaw.sin(), pitch.sin(), pitch.cos() * yaw.cos())
}

/// Shortest angle difference `to - from` in (-pi, pi].
pub fn angle_diff(from: f32, to: f32) -> f32 {
    let mut d = (to - from) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d <= -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

impl Camera {
    pub fn new() -> Self {
        Camera {
            mode: CamMode::Chase,
            handed: Handedness::Right,
            pos: Vec3::new(0.0, 5.0, -160.0),
            yaw: 0.0,
            pitch: -0.2,
            chase_yaw: 0.0,
            chase_init: false,
            chase_y: 0.0,
            chase_speed: 0.0,
            last_car: Vec3::ZERO,
            fov_deg: FOV_Y_DEG,
            zoom: 1.0,
            near: NEAR,
            far: FAR,
            race_view: Mat4::IDENTITY,
            roll: 0.0,
            free_speed: 0.0,
            free_vel: Vec3::ZERO,
            free_notch: FREE_SPEED_NOTCH,
            free_moving: false,
            free_saved: None,
            intro: IntroState::Off,
            finish: None,
            replay_view: None,
            replay_rig: ReplayRig::default(),
            replay_ahead: None,
            clip_view: None,
            clip_shot: false,
            water: Arc::default(),
            water_cam: WaterCamera::default(),
        }
    }

    /// The camera on screen: `mode`, or the race camera a clip switches to for a while.
    pub fn shown_mode(&self) -> CamMode {
        self.clip_view.map_or(self.mode, CamMode::Race)
    }

    /// The view from inside the car is on screen, where the game hides the own car.
    pub fn inside(&self) -> bool {
        self.shown_mode() == CamMode::Race(CAM3_INTERNAL) && !self.clip_shot
    }

    /// Shows a replay camera (or the chase camera again with `None`); switches to `CamMode::Chase`.
    pub fn set_replay_view(&mut self, view: Option<ReplayView>) {
        self.set_mode(CamMode::Chase);
        self.replay_view = view;
        self.replay_rig.reset();
    }

    /// Orbit controls (rotate, zoom); only while an orbit replay view is shown.
    pub fn update_replay_input(&mut self, dt: f32, input: replay::OrbitInput) {
        if matches!(self.replay_view, Some(ReplayView::Orbit | ReplayView::OrbitFollow)) {
            self.replay_rig.orbit.update(dt, input);
        }
    }

    fn uses_pose_view(&self) -> bool {
        matches!(self.mode, CamMode::Race(_))
            || (self.mode == CamMode::Chase && self.replay_view.is_some())
            || matches!(self.intro, IntroState::Playing { .. })
            || self.finish.is_some()
    }

    /// Orientation of the free camera: yaw about the world up, pitch about its own side axis (not limited: the race
    /// instance has no pitch clamp), then roll (the original builds RotateX(pitch), RotateY(yaw), RotateZ(roll)).
    pub fn free_rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Quat::from_rotation_z(self.roll)
    }

    /// Eye, orientation (forward +Z, up +Y) and vertical FOV of what is shown now.
    pub fn eye_pose(&self) -> (Vec3, Quat, f32) {
        if self.uses_pose_view() {
            let inv = self.race_view.inverse();
            let rot = Quat::from_mat3(&glam::Mat3::from_cols(
                -inv.x_axis.truncate().normalize(),
                inv.y_axis.truncate().normalize(),
                -inv.z_axis.truncate().normalize(),
            ));
            return (inv.w_axis.truncate(), rot, self.fov_deg);
        }
        let rot = if self.mode == CamMode::Free {
            self.free_rotation()
        } else {
            Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch)
        };
        (self.pos, rot, self.fov_deg)
    }

    /// Plays the default intro (see [`INTRO_DURATION`]) from the next `apply_default_intro` on.
    pub fn arm_default_intro(&mut self) {
        self.intro = IntroState::Armed;
    }

    /// The intro is armed or playing: the race does not start yet (the original waits while the clip plays).
    pub fn intro_active(&self) -> bool {
        !matches!(self.intro, IntroState::Off)
    }

    /// Clip time of the playing default intro.
    pub fn intro_time(&self) -> Option<f32> {
        match self.intro {
            IntroState::Playing { t, .. } => Some(t),
            _ => None,
        }
    }

    /// Stops the intro (a restart stops the clip).
    pub fn cancel_default_intro(&mut self) {
        self.intro = IntroState::Off;
    }

    /// Call each frame after the normal camera of the frame is set. `running`: the race is on screen (no loading).
    /// The end pose is the camera shown when the intro starts (`CamPtrGetCur` evaluated at time 0); `car` is the
    /// car at the start (position, rotation), which places the start key over the start block.
    pub fn apply_default_intro(&mut self, dt: f32, running: bool, skip: bool, car: (Vec3, Quat)) {
        if !running {
            return;
        }
        if matches!(self.intro, IntroState::Armed) {
            let (end_pos, end_rot, end_fov) = self.eye_pose();
            let (mid_pos, mid_rot) = intro_mid_key(end_pos, end_rot);
            let (start_pos, start_rot) = intro_start_key(car.0, car.1);
            self.intro = IntroState::Playing {
                t: 0.0,
                keys: [
                    IntroKey { t: 0.0, pos: start_pos, rot: start_rot, fov: INTRO_FOV },
                    IntroKey { t: INTRO_DURATION * 0.5, pos: mid_pos, rot: mid_rot, fov: INTRO_FOV },
                    IntroKey { t: INTRO_DURATION, pos: end_pos, rot: end_rot, fov: end_fov },
                ],
            };
        }
        let IntroState::Playing { t, keys } = self.intro else { return };
        let (pos, rot, fov) = intro_sample(&keys, t);
        let (fwd, up) = (rot * CAR_FORWARD_LOCAL, rot * Vec3::Y);
        self.pos = pos;
        self.race_view = glam::camera::rh::view::look_to_mat4(pos, fwd, up);
        self.fov_deg = fov;
        self.near = NEAR;
        self.far = FAR;
        if skip || t >= INTRO_DURATION {
            self.intro = IntroState::Off;
        } else {
            self.intro = IntroState::Playing { t: t + dt, keys };
        }
    }

    /// Starts the default finish clip from the camera shown now; no-op while it already plays.
    pub fn start_finish_clip(&mut self) {
        if self.finish.is_none() {
            let (pos, rot, fov) = self.eye_pose();
            self.finish = Some(FinishClip::new(pos, rot, fov));
        }
    }

    /// The finish clip has played to its end (or none plays).
    pub fn finish_clip_done(&self) -> bool {
        self.finish.is_none_or(|f| f.t >= FINISH_CLIP_DURATION)
    }

    pub fn cancel_finish_clip(&mut self) {
        self.finish = None;
    }

    /// Call each frame after the normal camera of the frame is set; overrides it while the finish clip is on.
    pub fn apply_finish_clip(&mut self, dt: f32) {
        let Some(f) = self.finish.as_mut() else { return };
        let pos = f.eye(f.t);
        f.t = (f.t + dt).min(FINISH_CLIP_DURATION);
        let (rot, fov) = (f.rot, f.fov);
        self.pos = pos;
        self.race_view = glam::camera::rh::view::look_to_mat4(pos, rot * CAR_FORWARD_LOCAL, rot * Vec3::Y);
        self.fov_deg = fov;
        self.near = NEAR;
        self.far = FAR;
    }

    pub fn dir(&self) -> Vec3 {
        yaw_pitch_to_dir(self.yaw, self.pitch)
    }

    pub fn set_mode(&mut self, mode: CamMode) {
        if mode == CamMode::Free && self.mode != CamMode::Free {
            let spawn = (FREE_SPAWN_CELLS * BLOCK_CELL, FREE_SPAWN_YAW, FREE_SPAWN_PITCH, 0.0);
            (self.pos, self.yaw, self.pitch, self.roll) = self.free_saved.unwrap_or(spawn);
            self.free_speed = 0.0;
            self.free_vel = Vec3::ZERO;
            self.free_moving = false;
        } else if self.mode == CamMode::Free && mode != CamMode::Free {
            self.free_saved = Some((self.pos, self.yaw, self.pitch, self.roll));
        }
        self.mode = mode;
        if mode != CamMode::Chase {
            self.replay_view = None;
        }
        if !matches!(mode, CamMode::Race(_)) {
            self.near = NEAR;
            self.far = FAR;
            self.fov_deg = FOV_Y_DEG;
        }
    }

    /// Race camera pose of the game: `view = look_at(position, position + forward, up)`.
    pub fn set_race_pose(&mut self, p: &CameraPose) {
        let pos = Vec3::from_array(p.position);
        let fwd = Vec3::from_array(p.forward).normalize_or(Vec3::Z);
        let up = Vec3::from_array(p.up).normalize_or(Vec3::Y);
        self.pos = pos;
        self.race_view = glam::camera::rh::view::look_to_mat4(pos, fwd, up);
        self.fov_deg = if p.fov_deg > 1.0 && p.fov_deg < 170.0 { p.fov_deg } else { FOV_Y_DEG };
        self.near = p.near.filter(|n| *n > 0.0).unwrap_or(NEAR);
        self.far = p.far.filter(|f| *f > self.near).unwrap_or(FAR);
        // Keep yaw/pitch current for switching to the free camera.
        self.yaw = fwd.x.atan2(fwd.z);
        self.pitch = fwd.y.clamp(-1.0, 1.0).asin();
    }

    /// Near the water the water camera takes the place of "Behind" and "Close" (and of our chase camera); the internal,
    /// free and replay cameras go below the surface.
    pub fn keep_above_water(&mut self, car: Vec3, rot: Quat) {
        let follows = match self.shown_mode() {
            CamMode::Race(c) => c != CAM3_INTERNAL,
            CamMode::Chase => self.replay_view.is_none(),
            CamMode::Free => false,
        };
        if !follows || self.water.is_empty() {
            self.water_cam.off();
        } else if let Some(pose) = self.water_cam.pose(&self.water, self.pos, car, rot) {
            self.set_race_pose(&pose);
        }
    }

    /// Mouse look of the free camera: `dx`, `dy` in pixels, `height` the window height in pixels, `roll_mode` while a
    /// Ctrl key is down. The original turns the per-frame mouse delta into yaw/pitch changes of
    /// `2 sin(fov/2) * FREE_TURN_RATE * delta` (the factor makes the turn follow the zoom); with Ctrl held
    /// `-delta x * FREE_TURN_RATE` goes into the roll instead. The unit of the original's mouse delta is not known;
    /// here one window height is 1 (draft). Pitch is not limited (no clamp on the race instance).
    pub fn mouse_look(&mut self, dx: f32, dy: f32, height: f32, roll_mode: bool) {
        let (dx, dy) = (dx / height.max(1.0), dy / height.max(1.0));
        let sign = if self.handed == Handedness::Left { 1.0 } else { -1.0 };
        if roll_mode {
            self.roll += FREE_TURN_RATE * dx * sign;
        } else {
            let k = 2.0 * (self.fov_deg.to_radians() * 0.5).sin();
            self.yaw += k * FREE_TURN_RATE * dx * sign;
            self.pitch -= k * FREE_TURN_RATE * dy;
        }
    }

    /// One mouse wheel notch (`delta` > 0 = away from the user): FOV -/+ 5 degrees within 10..100.
    pub fn wheel_fov(&mut self, delta: f32) {
        let step = if delta > 0.1 { -1.0 } else if delta < -0.1 { 1.0 } else { 0.0 };
        self.fov_deg = (self.fov_deg + step * FREE_FOV_STEP).clamp(FREE_FOV_MIN, FREE_FOV_MAX);
    }

    /// Free flight as in analysis of the original executable: the speed ramps up while a key is down (start
    /// [`FREE_START_SPEED`], +[`FREE_ACCEL`] per second, no limit) and is 0 again once all are up; the step
    /// `speed * dt * 2^(notch - 5)` along the camera axes (not normalised) feeds a velocity that is damped by
    /// [`FREE_DAMPING`] per frame and moves the camera.
    pub fn update_free(&mut self, dt: f32, mv: FreeMove) {
        if mv.held {
            if !self.free_moving {
                self.free_speed = FREE_START_SPEED;
            }
            self.free_speed += dt * FREE_ACCEL;
        } else {
            self.free_speed = 0.0;
        }
        self.free_moving = mv.held;
        let notch = 2.0_f32.powi(self.free_notch - FREE_SPEED_NOTCH);
        let q = self.free_rotation();
        // Local axes of the original: +X left, +Y up, +Z forward; our right is -X.
        let local = Vec3::new(-mv.right, mv.up, mv.forward);
        // Steady state of `vel = vel * d + step` is `step / (1 - d)`; the target keeps that for any frame time.
        let target = q * local * (self.free_speed * notch / (1.0 - FREE_DAMPING));
        let relax = 1.0 - FREE_DAMPING.powf(dt / FREE_DAMPING_REF_DT);
        self.free_vel += (target - self.free_vel) * relax;
        if self.free_vel.length_squared() * dt * dt < FREE_VEL_EPS2 {
            self.free_vel = Vec3::ZERO;
        }
        self.pos += self.free_vel * dt;
    }

    /// Chase camera modelled on TMNF camera 1; `speed` in m/s.
    pub fn update_chase(&mut self, dt: f32, car_pos: Vec3, car_rot: Quat, speed: f32) {
        if let Some(view) = self.replay_view {
            let pose = self.replay_rig.pose(view, dt, car_pos, car_rot, self.replay_ahead.take());
            self.set_race_pose(&pose);
            return;
        }
        if self.chase_init && (car_pos - self.last_car).length() > CHASE_SNAP_DISTANCE {
            self.chase_init = false;
        }
        self.last_car = car_pos;
        let smooth = |rate: f32| 1.0 - (-rate * dt).exp();
        let fwd = car_rot * CAR_FORWARD_LOCAL;
        let flat = Vec3::new(fwd.x, 0.0, fwd.z);
        if !self.chase_init {
            self.chase_init = true;
            self.chase_y = car_pos.y;
            self.chase_speed = speed.abs();
            if flat.length_squared() > 1e-4 {
                self.chase_yaw = flat.x.atan2(flat.z);
            }
        } else {
            if flat.length_squared() > 1e-4 {
                let target = flat.x.atan2(flat.z);
                self.chase_yaw += angle_diff(self.chase_yaw, target) * smooth(CHASE_YAW_RATE);
            }
            self.chase_y += (car_pos.y - self.chase_y) * smooth(CHASE_Y_RATE);
            self.chase_speed += (speed.abs() - self.chase_speed) * smooth(CHASE_SPEED_RATE);
        }
        let k = (self.chase_speed / CHASE_FULL_SPEED).clamp(0.0, 1.0);
        self.fov_deg = FOV_Y_DEG;
        let dist = CHASE_DISTANCE + CHASE_DISTANCE_SPEED_GAIN * k;
        let back = Vec3::new(self.chase_yaw.sin(), 0.0, self.chase_yaw.cos());
        self.pos = Vec3::new(car_pos.x, self.chase_y + CHASE_HEIGHT, car_pos.z) - back * dist;
        let look = car_pos + Vec3::Y * CHASE_LOOK_HEIGHT;
        let d = (look - self.pos).normalize_or_zero();
        // Keep yaw/pitch current for switching to the free camera.
        self.yaw = d.x.atan2(d.z);
        self.pitch = d.y.clamp(-1.0, 1.0).asin();
    }

    /// A new race: the free camera starts again at its spawn pose (the original creates it per player and race).
    pub fn reset_free_camera(&mut self) {
        self.free_saved = None;
    }

    pub fn snap_chase(&mut self) {
        self.chase_init = false;
        self.replay_rig.reset();
    }

    pub fn look_at(&mut self, pos: Vec3, target: Vec3) {
        self.mode = CamMode::Free;
        self.pos = pos;
        let d = (target - pos).normalize_or_zero();
        if d != Vec3::ZERO {
            self.yaw = d.x.atan2(d.z);
            self.pitch = d.y.clamp(-1.0, 1.0).asin();
        }
        self.fov_deg = FOV_Y_DEG;
    }

    pub fn view(&self) -> Mat4 {
        if self.uses_pose_view() {
            return self.race_view;
        }
        let d = self.dir();
        match self.handed {
            Handedness::Left => glam::camera::lh::view::look_to_mat4(self.pos, d, Vec3::Y),
            Handedness::Right if self.mode == CamMode::Free => {
                let q = self.free_rotation();
                glam::camera::rh::view::look_to_mat4(self.pos, q * Vec3::Z, q * Vec3::Y)
            }
            Handedness::Right => glam::camera::rh::view::look_to_mat4(self.pos, d, Vec3::Y),
        }
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        let fov = self.fov_deg.to_radians();
        match self.handed {
            Handedness::Left => glam::camera::lh::proj::directx::perspective(fov, aspect, self.near, self.far),
            Handedness::Right => glam::camera::rh::proj::directx::perspective(fov, aspect, self.near, self.far),
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

/// `p` lies inside the view frustum of `view_proj` (wgpu clip space, depth 0..1).
pub fn in_frustum(view_proj: Mat4, p: Vec3) -> bool {
    let c = view_proj * p.extend(1.0);
    c.w > 0.0 && c.x.abs() <= c.w && c.y.abs() <= c.w && c.z >= 0.0 && c.z <= c.w
}

/// `TMF_CAMLOG=<prefix>`: per frame of a race the shown camera, the car and whether the car is in view go to
/// `<prefix>.log`; from the first finish on a shot every 0.25 s of wall time goes to `<prefix>-<ms>.png` (diagnosis).
pub mod diag {
    use super::{Camera, in_frustum};
    use glam::Vec3;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Instant;

    pub struct Frame<'a> {
        pub race_ms: u64,
        pub watching: bool,
        pub finished: bool,
        pub clip: bool,
        pub car: Vec3,
        pub aspect: f32,
        pub phase: &'a str,
    }

    struct State {
        prefix: String,
        file: std::fs::File,
        start: Instant,
        shots_from: Option<Instant>,
        next_shot: u32,
    }

    static STATE: Mutex<Option<Option<State>>> = Mutex::new(None);

    /// Logs one frame; returns the path of a shot that is due.
    pub fn frame(cam: &Camera, f: &Frame) -> Option<PathBuf> {
        let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let st = g.get_or_insert_with(|| {
            let prefix = std::env::var("TMF_CAMLOG").ok()?;
            let file = std::fs::File::create(format!("{prefix}.log")).ok()?;
            Some(State { prefix, file, start: Instant::now(), shots_from: None, next_shot: 0 })
        });
        let st = st.as_mut()?;
        let now = Instant::now();
        let (eye, rot, fov) = cam.eye_pose();
        let fwd = rot * Vec3::Z;
        let vp = cam.proj(f.aspect) * cam.view();
        let seen = in_frustum(vp, f.car + Vec3::Y * 0.5);
        let aim = (f.car - eye).normalize_or_zero().dot(fwd.normalize_or_zero()).clamp(-1.0, 1.0).acos().to_degrees();
        let _ = writeln!(
            st.file,
            "t {:8.3} race {:6} watch {} fin {} clip {} phase {} mode {:?} shown {:?} rv {:?} eye {:.2} {:.2} {:.2} fwd {:.3} {:.3} {:.3} fov {:.1} car {:.2} {:.2} {:.2} dist {:.1} off {:.1} seen {}",
            now.duration_since(st.start).as_secs_f32(),
            f.race_ms,
            u8::from(f.watching),
            u8::from(f.finished),
            u8::from(f.clip),
            f.phase,
            cam.mode,
            cam.shown_mode(),
            cam.replay_view,
            eye.x,
            eye.y,
            eye.z,
            fwd.x,
            fwd.y,
            fwd.z,
            fov,
            f.car.x,
            f.car.y,
            f.car.z,
            (f.car - eye).length(),
            aim,
            u8::from(seen),
        );
        if f.finished || f.watching {
            st.shots_from.get_or_insert(now);
        }
        let from = st.shots_from?;
        let ms = now.duration_since(from).as_millis() as u32;
        (ms >= st.next_shot * 250).then(|| {
            st.next_shot = ms / 250 + 1;
            PathBuf::from(format!("{}-{:06}.png", st.prefix, ms))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_pose_looks_along_forward() {
        let mut cam = Camera::new();
        cam.set_mode(CamMode::Race(RaceCamera::Close));
        let pose = CameraPose {
            position: [10.0, 5.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            fov_deg: 75.0,
            near: Some(0.1),
            ..Default::default()
        };
        cam.set_race_pose(&pose);
        let target = Vec3::new(30.0, 5.0, 0.0);
        let clip = cam.proj(16.0 / 9.0) * cam.view() * target.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        assert!(clip.w > 0.0 && ndc.x.abs() < 1e-4 && ndc.y.abs() < 1e-4, "{ndc:?}");
        // Up is screen up.
        let above = cam.proj(1.0) * cam.view() * Vec3::new(30.0, 8.0, 0.0).extend(1.0);
        assert!(above.y / above.w > 0.0);
        assert_eq!(cam.near, 0.1);
        cam.set_mode(CamMode::Chase);
        assert_eq!(cam.near, NEAR);
    }

    #[test]
    fn view_cycle_skips_missing_race_cameras() {
        let stadium = |c: RaceCamera| c != RaceCamera::Cockpit;
        let close = CamMode::Race(RaceCamera::Close);
        let far = CamMode::Race(RaceCamera::Far);
        assert_eq!(next_view(close, stadium), far);
        assert_eq!(next_view(far, stadium), CamMode::Chase);
        assert_eq!(next_view(CamMode::Chase, stadium), close);
        assert_eq!(next_view(CamMode::Free, stadium), close);
        assert_eq!(next_view(CamMode::Chase, |_| false), CamMode::Chase);
    }

    #[test]
    fn camera_keys_clamp_to_the_last_camera() {
        assert_eq!(race_camera_for_key(1), CAM1_BEHIND);
        assert_eq!(race_camera_for_key(2), CAM2_CLOSE);
        for n in 3..=10 {
            assert_eq!(race_camera_for_key(n), CAM3_INTERNAL);
        }
    }

    #[test]
    fn camera_key_7_is_the_free_camera() {
        assert_eq!(view_for_key(7), Some(CamMode::Free));
        assert_eq!(view_for_key(3), Some(CamMode::Race(CAM3_INTERNAL)));
        assert_eq!(view_for_key(2), Some(CamMode::Race(CAM2_CLOSE)));
        for n in [4, 5, 6, 8, 9, 10] {
            assert_eq!(view_for_key(n), None, "key {n} has no camera in the set");
        }
    }

    #[test]
    fn internal_camera_is_rigid_in_the_vehicle_frame() {
        let pos = Vec3::new(784.0, 10.21, 203.2);
        let p = internal_pose(pos, Quat::IDENTITY);
        let eye = Vec3::from_array(p.position);
        assert!((eye - Vec3::new(784.0, 11.71, 203.9)).length() < 1e-4, "{eye:?}");
        assert_eq!(p.forward, [0.0, 0.0, 1.0]);
        assert_eq!(p.up, [0.0, 1.0, 0.0]);
        assert_eq!((p.fov_deg, p.near), (80.0, Some(0.2)));

        let rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) * Quat::from_rotation_z(0.3);
        let p = internal_pose(pos, rot);
        let eye = Vec3::from_array(p.position);
        assert!(((eye - pos) - rot * INTERNAL_EYE_LOCAL).length() < 1e-3, "f32 at 784 m");
        assert!((Vec3::from_array(p.forward) - rot * Vec3::Z).length() < 1e-5);
        assert!((Vec3::from_array(p.up) - rot * Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn projection_matches_the_captured_matrices() {
        // Capture 404/406: P11 = 1/tan(fov/2), P00 = P11 * h/w, P32 = -near, P22 = 1 (infinite far, standard Z).
        let mut cam = Camera::new();
        let (w, h) = (2560.0_f32, 1369.0_f32);
        let m = cam.proj(w / h);
        let p11 = 1.0 / (75.0_f32.to_radians() / 2.0).tan();
        assert!((m.y_axis.y - p11).abs() < 1e-4);
        assert!((m.x_axis.x - p11 * h / w).abs() < 1e-4);
        assert_eq!(cam.near, 0.2);
        cam.set_race_pose(&internal_pose(Vec3::ZERO, Quat::IDENTITY));
        let p11 = 1.0 / (80.0_f32.to_radians() / 2.0).tan();
        assert!((cam.proj(w / h).y_axis.y - p11).abs() < 1e-4);
        assert_eq!(cam.near, 0.2);
        cam.set_mode(CamMode::Chase);
        assert_eq!(cam.fov_deg, FOV_Y_DEG, "leaving the internal camera restores the chase FOV");
    }

    #[test]
    fn replay_view_replaces_the_chase_camera_until_another_mode_is_chosen() {
        let mut cam = Camera::new();
        cam.set_replay_view(Some(ReplayView::OrbitFollow));
        assert_eq!(cam.mode, CamMode::Chase);
        let car = Vec3::new(100.0, 10.0, 50.0);
        cam.update_chase(0.01, car, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), 20.0);
        assert_eq!(cam.fov_deg, replay::ORBIT_FOV_DEG);
        let clip = cam.proj(16.0 / 9.0) * cam.view() * car.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        assert!(clip.w > 0.0 && ndc.x.abs() < 1e-3 && ndc.y.abs() < 1e-3, "car in the centre: {ndc:?}");
        assert!(cam.pos.x < car.x - 5.0, "behind the car heading +X: {:?}", cam.pos);

        cam.set_mode(CamMode::Race(CAM1_BEHIND));
        assert_eq!(cam.replay_view, None);
        cam.set_mode(CamMode::Chase);
        cam.update_chase(0.01, car, Quat::IDENTITY, 0.0);
        assert_eq!(cam.fov_deg, FOV_Y_DEG, "plain chase camera again");
    }

    #[test]
    fn replay_camera_button_cycles_race_then_replay_views() {
        assert_eq!(replay_camera_slot(1), (CamMode::Race(CAM1_BEHIND), None));
        assert_eq!(replay_camera_slot(3), (CamMode::Race(CAM3_INTERNAL), None));
        assert_eq!(replay_camera_slot(4), (CamMode::Chase, Some(ReplayView::Orbit)));
        assert_eq!(replay_camera_slot(REPLAY_CAMERA_SLOTS), (CamMode::Chase, Some(ReplayView::Trackside)));
        let mut cam = Camera::new();
        cam.set_replay_view(Some(ReplayView::Orbit));
        let lon = cam.replay_rig.orbit.longitude;
        cam.update_replay_input(0.5, replay::OrbitInput { yaw: 1.0, ..Default::default() });
        assert!((cam.replay_rig.orbit.longitude - lon - 0.4).abs() < 1e-5);
    }

    #[test]
    fn angle_diff_wraps_shortest() {
        let pi = std::f32::consts::PI;
        assert!((angle_diff(0.1, 0.3) - 0.2).abs() < 1e-6);
        assert!((angle_diff(pi - 0.1, -pi + 0.1) - 0.2).abs() < 1e-5);
        assert!((angle_diff(-pi + 0.1, pi - 0.1) + 0.2).abs() < 1e-5);
    }

    #[test]
    fn chase_camera_sits_behind_car_and_follows_heading() {
        let mut cam = Camera::new();
        let mut rot = Quat::IDENTITY;
        for _ in 0..10 {
            cam.update_chase(0.01, Vec3::ZERO, rot, 0.0);
        }
        assert!(cam.pos.z < -5.0 && cam.pos.y > 1.0, "{:?}", cam.pos);
        rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        cam.update_chase(0.016, Vec3::ZERO, rot, 0.0);
        let early = cam.chase_yaw;
        assert!(early > 0.0 && early < std::f32::consts::FRAC_PI_2);
        for _ in 0..600 {
            cam.update_chase(0.016, Vec3::ZERO, rot, 0.0);
        }
        assert!((cam.chase_yaw - std::f32::consts::FRAC_PI_2).abs() < 0.01);
        assert!(cam.pos.x < -5.0);
    }

    fn flying(cam: &mut Camera, secs: f32, fps: f32, mv: FreeMove) {
        for _ in 0..(secs * fps) as usize {
            cam.update_free(1.0 / fps, mv);
        }
    }

    const FWD: FreeMove = FreeMove { forward: 1.0, right: 0.0, up: 0.0, held: true };

    #[test]
    fn free_cam_speed_ramps_with_flight_time() {
        // Speed after t seconds is 1 + 50 t (start speed, acceleration); the damped velocity settles at
        // speed / (1 - 0.5) per second, so it keeps rising the longer a key stays down.
        let mut cam = Camera::new();
        cam.pos = Vec3::ZERO;
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        let mut last = 0.0;
        for t in [0.5_f32, 1.0, 2.0, 4.0] {
            let mut c = Camera::new();
            c.yaw = 0.0;
            c.pitch = 0.0;
            flying(&mut c, t, 120.0, FWD);
            let steady = (FREE_START_SPEED + FREE_ACCEL * t) / (1.0 - FREE_DAMPING);
            let v = c.free_vel.length();
            assert!((v - steady).abs() / steady < 0.08, "t={t}: {v} vs {steady}");
            assert!(v > last);
            last = v;
        }
        flying(&mut cam, 1.0, 60.0, FWD);
        assert!(cam.pos.z > 10.0 && cam.pos.x.abs() < 1e-3, "{:?}", cam.pos);
    }

    #[test]
    fn free_cam_speed_resets_when_all_keys_are_released() {
        let mut cam = Camera::new();
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        flying(&mut cam, 2.0, 60.0, FWD);
        assert!(cam.free_speed > 90.0);
        cam.update_free(1.0 / 60.0, FreeMove::default());
        assert_eq!(cam.free_speed, 0.0);
        flying(&mut cam, 1.0, 60.0, FreeMove::default());
        assert!(cam.free_vel.length() < 0.5, "{:?}", cam.free_vel);
        cam.update_free(0.01, FWD);
        assert!((cam.free_speed - (FREE_START_SPEED + FREE_ACCEL * 0.01)).abs() < 1e-5);
    }

    #[test]
    fn free_cam_axes_follow_the_view_and_right_is_minus_x() {
        let mut cam = Camera::new();
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        cam.pos = Vec3::ZERO;
        flying(&mut cam, 0.5, 60.0, FreeMove { right: 1.0, held: true, ..Default::default() });
        assert!(cam.pos.x < -1.0 && cam.pos.z.abs() < 1e-3, "{:?}", cam.pos);
        let mut up = Camera::new();
        up.yaw = 0.0;
        up.pitch = 0.0;
        flying(&mut up, 0.5, 60.0, FreeMove { up: 1.0, held: true, ..Default::default() });
        assert!(up.pos.y > 1.0);
        let mut pitched = Camera::new();
        pitched.yaw = 0.0;
        pitched.pitch = std::f32::consts::FRAC_PI_2;
        pitched.pos = Vec3::ZERO;
        flying(&mut pitched, 0.5, 60.0, FWD);
        assert!(pitched.pos.y > 1.0, "forward goes where the camera looks");
    }

    #[test]
    fn free_cam_distance_does_not_depend_on_frame_rate() {
        let fly = |fps: f32| {
            let mut c = Camera::new();
            c.yaw = 0.0;
            c.pitch = 0.0;
            c.pos = Vec3::ZERO;
            flying(&mut c, 2.0, fps, FWD);
            c.pos.z
        };
        let (a, b) = (fly(60.0), fly(240.0));
        assert!((a - b).abs() / a < 0.05, "{a} vs {b}");
    }

    #[test]
    fn free_cam_look_scales_with_fov_and_has_no_pitch_limit() {
        let mut cam = Camera::new();
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        cam.fov_deg = 90.0;
        cam.handed = Handedness::Right;
        cam.mouse_look(0.0, -1080.0, 1080.0, false);
        let k = 2.0 * 45.0_f32.to_radians().sin();
        assert!((cam.pitch - k * FREE_TURN_RATE).abs() < 1e-5);
        cam.mouse_look(0.0, -1080.0, 1080.0, false);
        assert!(cam.pitch > 2.0, "pitch is not clamped: {}", cam.pitch);
        let before = cam.yaw;
        cam.mouse_look(10.0, 0.0, 1080.0, false);
        assert!(cam.yaw != before);
        cam.mouse_look(10.0, 0.0, 1080.0, true);
        assert!(cam.roll != 0.0);
    }

    #[test]
    fn free_cam_wheel_changes_fov_in_steps_of_five() {
        let mut cam = Camera::new();
        cam.fov_deg = 75.0;
        cam.wheel_fov(1.0);
        assert_eq!(cam.fov_deg, 70.0);
        cam.wheel_fov(-1.0);
        cam.wheel_fov(-1.0);
        assert_eq!(cam.fov_deg, 80.0);
        for _ in 0..40 {
            cam.wheel_fov(1.0);
        }
        assert_eq!(cam.fov_deg, FREE_FOV_MIN);
        for _ in 0..40 {
            cam.wheel_fov(-1.0);
        }
        assert_eq!(cam.fov_deg, FREE_FOV_MAX);
    }

    #[test]
    fn cursor_capture_returns_with_the_window_focus() {
        let mut g = GrabState::new(true);
        assert!(!g.active());
        g.set_wanted(true);
        assert!(g.active());
        g.set_focused(false);
        assert!(!g.active(), "tabbed out or minimised: the capture is released");
        assert!(g.wanted(), "the camera still wants it");
        g.set_focused(true);
        assert!(g.active(), "back in the window the capture is applied again");
        g.set_wanted(false);
        g.set_focused(false);
        g.set_focused(true);
        assert!(!g.active(), "another camera: nothing to restore");
    }

    #[test]
    fn default_intro_eases_from_above_behind_into_the_chosen_camera() {
        let end_pos = Vec3::new(100.0, 10.0, 50.0);
        let end_rot = Quat::from_rotation_y(0.7);
        let (mid_pos, mid_rot) = intro_mid_key(end_pos, end_rot);
        assert!((mid_pos - (end_pos + end_rot * Vec3::new(0.0, 50.0, -100.0))).length() < 1e-4);
        // The mid key looks at the origin of the end pose.
        let to_end = (end_pos - mid_pos).normalize();
        assert!(((mid_rot * Vec3::Z) - to_end).length() < 1e-4);
        let keys = [
            IntroKey { t: 0.0, pos: mid_pos, rot: mid_rot, fov: 90.0 },
            IntroKey { t: 1.5, pos: mid_pos, rot: mid_rot, fov: 90.0 },
            IntroKey { t: 3.0, pos: end_pos, rot: end_rot, fov: 75.0 },
        ];
        let (p, _, f) = intro_sample(&keys, 1.5);
        assert!((p - mid_pos).length() < 1e-3 && (f - 90.0).abs() < 1e-3);
        let (p, _, f) = intro_sample(&keys, 2.25);
        assert!((p - mid_pos.lerp(end_pos, 0.5)).length() < 1e-2, "cosine ease is 0.5 at the middle of the segment");
        assert!((f - 82.5).abs() < 1e-3);
        let (p, _, f) = intro_sample(&keys, 2.0);
        let s = (1.0 - (std::f32::consts::PI / 3.0).cos()) * 0.5;
        assert!((p - mid_pos.lerp(end_pos, s)).length() < 1e-2);
        assert!(f > 80.0);
        let (p, _, f) = intro_sample(&keys, 9.0);
        assert!((p - end_pos).length() < 1e-4 && (f - 75.0).abs() < 1e-4);
    }

    #[test]
    fn default_intro_blocks_the_start_for_three_seconds_and_lands_on_the_chosen_camera() {
        let mut cam = Camera::new();
        cam.set_race_pose(&CameraPose {
            position: [0.0, 2.0, -7.0],
            forward: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            fov_deg: 75.0,
            ..Default::default()
        });
        cam.set_mode(CamMode::Race(CAM1_BEHIND));
        cam.arm_default_intro();
        assert!(cam.intro_active());
        let car = (Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY);
        cam.apply_default_intro(0.0, false, false, car);
        assert!(cam.intro_active(), "waiting for the loading screen");
        let mut t = 0.0;
        let mut high = 0.0_f32;
        while cam.intro_active() && t < 5.0 {
            cam.apply_default_intro(1.0 / 60.0, true, false, car);
            high = high.max(cam.pos.y);
            t += 1.0 / 60.0;
        }
        assert!(high > 50.0, "starts 50 m above the car pose: {high}");
        assert!((t - INTRO_DURATION).abs() < 0.1, "{t}");
        assert!((cam.pos - Vec3::new(0.0, 2.0, -7.0)).length() < 0.05);
        assert!((cam.fov_deg - 75.0).abs() < 0.5);
        cam.arm_default_intro();
        cam.cancel_default_intro();
        assert!(!cam.intro_active(), "a restart stops the clip");
    }

    #[test]
    fn default_intro_starts_at_the_editor_camera_over_the_start_block() {
        // TMVS capture 005/006 (RallyA3, loading screen and first intro frame): eye (812.75, 307.79, 368.00),
        // forward (-0.522, -0.853, 0), vertical FOV 60; the car stands at about (660.4, 54.6, 368) facing -X.
        let mut cam = Camera::new();
        cam.set_race_pose(&CameraPose {
            position: [665.5, 57.93, 368.0],
            forward: [-0.973, -0.230, 0.0],
            up: [-0.230, 0.973, 0.0],
            fov_deg: 75.0,
            ..Default::default()
        });
        cam.set_mode(CamMode::Race(CAM1_BEHIND));
        cam.arm_default_intro();
        let car_rot = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        cam.apply_default_intro(0.0, true, false, (Vec3::new(660.4, 54.6, 368.0), car_rot));
        let (pos, rot, fov) = cam.eye_pose();
        assert!((pos - Vec3::new(812.75, 307.79, 368.0)).length() < 0.1, "{pos}");
        assert!((rot * Vec3::Z - Vec3::new(-0.522, -0.853, 0.0)).length() < 2e-3, "{}", rot * Vec3::Z);
        assert!((rot * Vec3::Y).y > 0.0, "upright");
        assert!((fov - 60.0).abs() < 1e-3);
    }

    #[test]
    fn finish_clip_backs_off_seven_metres_and_rises_four_in_three_seconds() {
        let mut cam = Camera::new();
        let fwd = Vec3::new(0.0, -0.2, 1.0).normalize();
        cam.set_race_pose(&CameraPose {
            position: [10.0, 20.0, 30.0],
            forward: fwd.to_array(),
            up: [0.0, 1.0, 0.0],
            fov_deg: 75.0,
            ..Default::default()
        });
        cam.set_mode(CamMode::Race(CAM1_BEHIND));
        cam.start_finish_clip();
        assert!(!cam.finish_clip_done());
        let mut t = 0.0;
        while !cam.finish_clip_done() && t < 5.0 {
            cam.apply_finish_clip(1.0 / 60.0);
            t += 1.0 / 60.0;
        }
        assert!((t - FINISH_CLIP_DURATION).abs() < 0.05, "{t}");
        cam.apply_finish_clip(1.0 / 60.0);
        let (pos, rot, fov) = cam.eye_pose();
        let want = Vec3::new(10.0, 24.0, 30.0) - fwd * 7.0;
        assert!((pos - want).length() < 1e-2, "{pos} vs {want}");
        assert!((rot * Vec3::Z - fwd).length() < 1e-3, "rotation stays");
        assert!((fov - 75.0).abs() < 1e-3);
        cam.cancel_finish_clip();
        assert!(cam.finish_clip_done());
    }

    #[test]
    fn look_at_points_camera_at_target_in_both_handednesses() {
        for handed in [Handedness::Left, Handedness::Right] {
            let mut cam = Camera::new();
            cam.handed = handed;
            let target = Vec3::new(10.0, 40.0, 300.0);
            cam.look_at(Vec3::new(0.0, 100.0, 0.0), target);
            assert_eq!(cam.mode, CamMode::Free);
            let clip = cam.proj(16.0 / 9.0) * cam.view() * target.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            assert!(ndc.x.abs() < 1e-3 && ndc.y.abs() < 1e-3, "{handed:?}: target not at the image centre {ndc:?}");
            assert!(clip.w > 0.0);
        }
    }

    #[test]
    fn chase_camera_smooths_bumps_but_follows_real_height_changes() {
        let mut cam = Camera::new();
        for _ in 0..100 {
            cam.update_chase(0.01, Vec3::new(0.0, 10.0, 0.0), Quat::IDENTITY, 30.0);
        }
        let base = cam.pos.y;
        cam.update_chase(0.002, Vec3::new(0.0, 10.2, 0.0), Quat::IDENTITY, 30.0);
        assert!(cam.pos.y - base < 0.05, "zu nervoes: {}", cam.pos.y - base);
        for _ in 0..100 {
            cam.update_chase(0.01, Vec3::new(0.0, 15.0, 0.0), Quat::IDENTITY, 30.0);
        }
        assert!((cam.pos.y - (15.0 + CHASE_HEIGHT)).abs() < 0.1);
    }

    #[test]
    fn chase_camera_snaps_on_teleport_and_widens_with_speed() {
        let mut cam = Camera::new();
        cam.update_chase(0.01, Vec3::ZERO, Quat::IDENTITY, 0.0);
        let slow_dist = (cam.pos - Vec3::new(0.0, cam.pos.y, 0.0)).length();
        for _ in 0..400 {
            cam.update_chase(0.01, Vec3::ZERO, Quat::IDENTITY, 83.0);
        }
        let fast_dist = (cam.pos - Vec3::new(0.0, cam.pos.y, 0.0)).length();
        assert!(fast_dist > slow_dist + 2.0, "{slow_dist} -> {fast_dist}");
        assert_eq!(cam.fov_deg, FOV_Y_DEG, "no speed-dependent FOV");
        let rot = Quat::from_rotation_y(std::f32::consts::PI);
        cam.update_chase(0.01, Vec3::new(500.0, 3.0, 500.0), rot, 0.0);
        assert!(angle_diff(cam.chase_yaw, std::f32::consts::PI).abs() < 1e-3);
        assert!((cam.pos.y - (3.0 + CHASE_HEIGHT)).abs() < 1e-3);
        cam.snap_chase();
        cam.update_chase(0.01, Vec3::new(500.0, 3.0, 500.0), Quat::IDENTITY, 0.0);
        assert!(cam.chase_yaw.abs() < 1e-3);
    }

    #[test]
    fn free_camera_spawns_high_above_the_map_and_keeps_its_pose_within_a_race() {
        let mut cam = Camera::new();
        cam.update_chase(0.01, Vec3::new(500.0, 3.0, 500.0), Quat::IDENTITY, 0.0);
        cam.set_mode(CamMode::Free);
        assert_eq!(cam.pos, Vec3::new(160.0, 400.0, 160.0));
        let d = cam.free_rotation() * Vec3::Z;
        assert!(d.y < -0.7 && d.x > 0.4 && d.z > 0.4, "looks down into the map: {d}");
        cam.pos = Vec3::new(1.0, 2.0, 3.0);
        cam.set_mode(CamMode::Chase);
        cam.update_chase(0.01, Vec3::new(500.0, 3.0, 500.0), Quat::IDENTITY, 0.0);
        cam.set_mode(CamMode::Free);
        assert_eq!(cam.pos, Vec3::new(1.0, 2.0, 3.0), "the same instance comes back");
        cam.set_mode(CamMode::Chase);
        cam.reset_free_camera();
        cam.set_mode(CamMode::Free);
        assert_eq!(cam.pos.y, 400.0, "a new race spawns it again");
    }
}
