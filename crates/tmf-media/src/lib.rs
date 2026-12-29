//! Engine-independent evaluation of MediaTracker clips decoded by [`tmf_gbx::mediatracker`]:
//! what a clip shows at clip time `t` (camera, fades, 2D overlays, time speed, shake, audio, colour grading,
//! ghosts) and which in-game clip a car position triggers.
//!
//! Conventions as in the game: Y up, metres, right-handed, forward = +Z, quaternions `[x, y, z, w]`.
//! Clip time in seconds from the clip start. Interpolation rules that the files do not state are documented
//! per function; they are the best reading of the data, not ported code.

use tmf_gbx::mediatracker::{
    ClipTrigger,
    Block, CameraKey, Clip, ClipGroup, Effect, EffectKey, FxColorsKey, Interpolation, OrbitalKey, Triangles,
};

pub use tmf_gbx::mediatracker;

pub mod edit;
pub mod files;
pub mod from_replay;
pub mod overview;
pub mod session;

pub use session::{ClipSource, Session};

/// Pose of the entity that anchors/targets refer to (index 0 = local player's car).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

/// Outside state a clip depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    /// Car pose for anchor/target 0. Without it, anchored/targeted keys use their stored values as world values.
    pub player: Option<Pose>,
    /// Aim targeted keys (target 0) at the player. The game resolves Target as a ghost id of the clip player
    /// (analysis of the original executable) and, when it resolves, ignores the key's angles; their stored
    /// pitch/yaw/roll is what the editor last showed. Ghost 0 is the replayed run in a replay's clip and in the
    /// end-race replay (clips built from the ghosts); for the live race's intro and in-game clips the mapping is
    /// not checked, so it stays off there.
    pub follow_targets: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraState {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    /// Vertical field of view in degrees.
    pub fov: f32,
    /// Whether the anchored entity (car) is drawn; only meaningful with an anchor.
    pub anchor_visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Camera<'a> {
    /// Free camera from CameraCustom/CameraPath.
    Free(CameraState),
    /// One of the game's race cameras by name (`Internal`, `<Default>`, `Behind`, ...).
    Game { name: &'a str },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeState {
    pub color: [f32; 3],
    /// 0 = invisible, 1 = fully covered.
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayContent<'a> {
    /// Text with TM formatting codes (`$s`, `$o`, `$fff`, ...) untouched.
    Text { text: &'a str, color: [f32; 3] },
    /// Image file as stored (relative to the user/game folder); may be empty.
    Image { path: &'a str },
    /// Screen-space triangles (x, y in -1..1, z unused), interpolated between keys.
    Triangles { positions: Vec<[f32; 3]>, colors: &'a [[f32; 4]], triangles: &'a [[u32; 3]] },
}

/// 2D element on screen. Placement as in `CControlEffectSimi`: `position` in screen units (x right, y up,
/// roughly -1..1 for the screen height), `scale`, `rotation` in radians, `depth` 0 front .. 1 back.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay<'a> {
    pub content: OverlayContent<'a>,
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub opacity: f32,
    pub depth: f32,
    pub centered: bool,
    /// Track index (draw order: later tracks on top at equal depth).
    pub track: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    pub intensity: f32,
    pub speed: f32,
    /// Suggested camera offset (metres) and angle offset (radians, pitch/yaw/roll); see [`shake_offset`].
    pub offset: [f32; 3],
    pub angles: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub music: f32,
    pub sound: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomState {
    pub intensity: f32,
    pub sensitivity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurDepthState {
    pub lens_size: f32,
    pub force_focus: bool,
    pub focus_z: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoState {
    pub up_to_max: f32,
    pub screen_distance: f32,
}

/// A sound block playing at this instant. The audio layer starts the file when the block becomes active
/// and sets `volume`/`pan` while it plays; `position` is seconds since the block's start.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundState<'a> {
    pub path: &'a str,
    pub position: f32,
    pub volume: f32,
    pub pan: f32,
    pub looping: bool,
    pub play_count: u32,
    /// Track index (identifies the block together with `block`).
    pub track: usize,
    pub block: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostState {
    /// Node index of the ghost (`CGameCtnGhost`) in the file.
    pub ghost_node: u32,
    /// Time into the ghost's recording in seconds.
    pub ghost_time: f32,
}

/// Everything a clip contributes at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame<'a> {
    pub camera: Option<Camera<'a>>,
    /// Fades of all tracks composed in track order (alpha "over").
    pub fade: Option<FadeState>,
    pub overlays: Vec<Overlay<'a>>,
    /// Game-time speed factor from a Time block (1 without).
    pub time_speed: f32,
    /// Game time set by a Time block.
    pub game_time: Option<f32>,
    pub shake: Option<Shake>,
    pub volumes: Option<Volumes>,
    pub colors: Option<FxColorsKey>,
    pub motion_blur: bool,
    pub trails: bool,
    pub ghosts: Vec<GhostState>,
    pub bloom: Option<BloomState>,
    pub blur_depth: Option<BlurDepthState>,
    pub stereo: Option<StereoState>,
    pub sounds: Vec<SoundState<'a>>,
    /// False once `t` is past the clip's end.
    pub running: bool,
}

/// Clip state at clip time `t`.
///
/// A block is active on `[start, end]` of its keys. A track with `keep_playing` holds the state of its last
/// block after that block ends. Where several tracks drive the same output (camera, time, volumes,
/// colours), the later track wins.
pub fn evaluate<'a>(clip: &'a Clip, t: f32, ctx: &Context) -> Frame<'a> {
    let mut f = Frame {
        camera: None,
        fade: None,
        overlays: Vec::new(),
        time_speed: 1.0,
        game_time: None,
        shake: None,
        volumes: None,
        colors: None,
        motion_blur: false,
        trails: false,
        ghosts: Vec::new(),
        bloom: None,
        blur_depth: None,
        stereo: None,
        sounds: Vec::new(),
        running: t <= clip.duration(),
    };
    for (ti, track) in clip.tracks.iter().enumerate() {
        let last = track.blocks.iter().map(|b| b.range().1).fold(f32::NEG_INFINITY, f32::max);
        for (bi, block) in track.blocks.iter().enumerate() {
            let (start, end) = block.range();
            let held = track.keep_playing && end >= last && t > end;
            if !(t >= start && t <= end) && !held {
                continue;
            }
            let bt = t.min(end);
            apply(&mut f, block, bt, (ti, bi), ctx);
        }
    }
    f
}

fn apply<'a>(f: &mut Frame<'a>, block: &'a Block, t: f32, (track, block_index): (usize, usize), ctx: &Context) {
    match block {
        Block::CameraCustom { keys } => {
            if let Some(c) = camera_custom(keys, t, ctx) {
                f.camera = Some(Camera::Free(c));
            }
        }
        Block::CameraPath { keys } => {
            if let Some(c) = camera_path(keys, t, ctx) {
                f.camera = Some(Camera::Free(c));
            }
        }
        Block::CameraGame { camera, .. } => f.camera = Some(Camera::Game { name: camera }),
        Block::Fade { keys, color, .. } => {
            let alpha = linear_keys(keys, t, |k| k.time, |k| k.opacity).unwrap_or(0.0).clamp(0.0, 1.0);
            f.fade = Some(match f.fade {
                None => FadeState { color: *color, alpha },
                Some(below) => {
                    let a = alpha + below.alpha * (1.0 - alpha);
                    let mix = |i: usize| {
                        if a > 0.0 { (color[i] * alpha + below.color[i] * below.alpha * (1.0 - alpha)) / a } else { 0.0 }
                    };
                    FadeState { color: [mix(0), mix(1), mix(2)], alpha: a }
                }
            });
        }
        Block::Text { text, effect, color } => {
            if let Some(o) = overlay(effect, t, track, OverlayContent::Text { text, color: *color }) {
                f.overlays.push(o);
            }
        }
        Block::Image { effect, image } => {
            if let Some(o) = overlay(effect, t, track, OverlayContent::Image { path: &image.path }) {
                f.overlays.push(o);
            }
        }
        Block::Triangles2D(tri) => f.overlays.push(triangles_overlay(tri, t, track)),
        Block::Triangles3D(_) => {}
        Block::Trails { .. } => f.trails = true,
        Block::FxBlurMotion { .. } => f.motion_blur = true,
        Block::Shake { keys } => {
            if let (Some(intensity), Some(speed)) = (
                linear_keys(keys, t, |k| k.time, |k| k.intensity),
                linear_keys(keys, t, |k| k.time, |k| k.speed),
            ) {
                let (offset, angles) = shake_offset(t, intensity, speed);
                f.shake = Some(Shake { intensity, speed, offset, angles });
            }
        }
        Block::MusicEffect { keys } => {
            if let (Some(music), Some(sound)) = (
                linear_keys(keys, t, |k| k.time, |k| k.music_volume),
                linear_keys(keys, t, |k| k.time, |k| k.sound_volume),
            ) {
                f.volumes = Some(Volumes { music, sound });
            }
        }
        Block::FxColors { keys } => f.colors = fx_colors(keys, t),
        Block::Time { keys } => {
            if let Some((value, speed)) = time_curve(keys, t) {
                f.game_time = Some(value);
                f.time_speed = speed;
            }
        }
        Block::Ghost { start, ghost_node, offset, .. } => {
            f.ghosts.push(GhostState { ghost_node: *ghost_node, ghost_time: t - start + offset })
        }
        Block::CameraOrbital { keys } => {
            if let Some(c) = camera_orbital(keys, t, ctx) {
                f.camera = Some(Camera::Free(c));
            }
        }
        Block::FxBloom { keys } => {
            if let (Some(intensity), Some(sensitivity)) =
                (linear_keys(keys, t, |k| k.time, |k| k.intensity), linear_keys(keys, t, |k| k.time, |k| k.sensitivity))
            {
                f.bloom = Some(BloomState { intensity, sensitivity });
            }
        }
        Block::FxBlurDepth { keys } => {
            if let Some((i, s)) = segment(keys.iter().map(|k| k.time), t) {
                let a = &keys[i];
                let b = keys.get(i + 1).unwrap_or(a);
                f.blur_depth = Some(BlurDepthState {
                    lens_size: lerp(a.lens_size, b.lens_size, s),
                    force_focus: a.force_focus,
                    focus_z: lerp(a.focus_z, b.focus_z, s),
                });
            }
        }
        Block::Stereo3d { keys } => {
            if let (Some(up_to_max), Some(screen_distance)) =
                (linear_keys(keys, t, |k| k.time, |k| k.up_to_max), linear_keys(keys, t, |k| k.time, |k| k.screen_distance))
            {
                f.stereo = Some(StereoState { up_to_max, screen_distance });
            }
        }
        Block::Sound(sound) => {
            let keys = sound.keys();
            if let (Some(volume), Some(pan)) =
                (linear_keys(keys, t, |k| k.time, |k| k.volume), linear_keys(keys, t, |k| k.time, |k| k.pan))
            {
                f.sounds.push(SoundState {
                    path: sound.path(),
                    position: t - sound.range().0,
                    volume,
                    pan,
                    looping: sound.looping(),
                    play_count: sound.play_count(),
                    track,
                    block: block_index,
                });
            }
        }
    }
}

/// Segment of sorted key times containing `t`: `(i, s)` with `s` in 0..1 between key `i` and `i + 1`.
fn segment(times: impl Iterator<Item = f32>, t: f32) -> Option<(usize, f32)> {
    let ts: Vec<f32> = times.collect();
    let n = ts.len();
    if n == 0 {
        return None;
    }
    if n == 1 || t <= ts[0] {
        return Some((0, 0.0));
    }
    if t >= ts[n - 1] {
        return Some((n - 1, 0.0));
    }
    let i = ts.windows(2).position(|w| t >= w[0] && t < w[1]).unwrap_or(n - 2);
    let dt = ts[i + 1] - ts[i];
    Some((i, if dt > 0.0 { (t - ts[i]) / dt } else { 0.0 }))
}

fn lerp(a: f32, b: f32, s: f32) -> f32 {
    a + (b - a) * s
}

fn lerp3(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [lerp(a[0], b[0], s), lerp(a[1], b[1], s), lerp(a[2], b[2], s)]
}

fn linear_keys<K>(keys: &[K], t: f32, time: impl Fn(&K) -> f32, value: impl Fn(&K) -> f32) -> Option<f32> {
    let (i, s) = segment(keys.iter().map(&time), t)?;
    let a = value(&keys[i]);
    Some(keys.get(i + 1).map_or(a, |b| lerp(a, value(b), s)))
}

fn hermite(p0: f32, m0: f32, p1: f32, m1: f32, s: f32) -> f32 {
    let (s2, s3) = (s * s, s * s * s);
    (2.0 * s3 - 3.0 * s2 + 1.0) * p0 + (s3 - 2.0 * s2 + s) * m0 + (-2.0 * s3 + 3.0 * s2) * p1 + (s3 - s2) * m1
}

/// Automatic Hermite tangents of key `i` in segment units (incoming, outgoing): the velocity through the key,
/// `(p[i+1] - p[i-1]) / (t[i+1] - t[i-1])`, times the length of the incoming or outgoing segment; one-sided
/// differences at the ends. With evenly spaced keys this is the Catmull-Rom `(p[i+1] - p[i-1]) / 2` that the
/// editor stores when a key is switched to FixedTangent; unevenly spaced keys no longer overshoot wildly on a
/// long segment next to a short one (a 1 s and a 21 s segment would otherwise scale the tangent 21 times).
fn auto_tangents(times: &[f32], values: &[f32], i: usize) -> (f32, f32) {
    let n = values.len();
    if n < 2 {
        return (0.0, 0.0);
    }
    if i == 0 {
        let d = values[1] - values[0];
        return (d, d);
    }
    if i == n - 1 {
        let d = values[n - 1] - values[n - 2];
        return (d, d);
    }
    let (dp, dn) = (times[i] - times[i - 1], times[i + 1] - times[i]);
    if dp + dn <= 0.0 {
        return (0.0, 0.0);
    }
    let v = (values[i + 1] - values[i - 1]) / (dp + dn);
    (v * dp, v * dn)
}

fn spline(times: &[f32], values: &[f32], i: usize, s: f32) -> f32 {
    if i + 1 >= values.len() {
        return values[i];
    }
    let (_, m0) = auto_tangents(times, values, i);
    let (m1, _) = auto_tangents(times, values, i + 1);
    hermite(values[i], m0, values[i + 1], m1, s)
}

/// Hermite tangent of key `i` as the game's `CameraCustom` computes it (analysis of the original executable, reported by
/// the camera strand from Ghidra): `(p[i+1] - p[i-1]) / 2` by key index, not weighted by the key times. At the
/// ends the one-sided difference is used (the ends are not confirmed).
fn index_tangent(values: &[f32], i: usize) -> f32 {
    let n = values.len();
    match i {
        _ if n < 2 => 0.0,
        0 => values[1] - values[0],
        _ if i == n - 1 => values[n - 1] - values[n - 2],
        _ => 0.5 * (values[i + 1] - values[i - 1]),
    }
}

/// Keys whose anchor or target differ cannot be blended (the game holds the first key's value).
fn interpolable(a: &CameraKey, b: &CameraKey) -> bool {
    a.anchor == b.anchor && a.anchor_rot == b.anchor_rot && a.target == b.target
}

/// Raw (world or anchor-relative) camera key at `t`: position, pitch/yaw/roll, fov, target offset.
/// As `CameraCustom::GetValue` (analysis of the original executable, reported by the camera strand): only the position follows the segment's
/// first key's mode on a Hermite curve, with the tangent `p1 - p0` for Linear (a straight line), the index tangent
/// of [`index_tangent`] for Hermite and the stored right/left tangents for FixedTangent; angles, fov and the target
/// offset are always linear. None, and keys that cannot be blended ([`interpolable`]), hold the first key.
/// Angles are interpolated as stored (no wrapping), like the key values.
pub fn camera_key_at(keys: &[CameraKey], t: f32) -> Option<(usize, [f32; 3], [f32; 3], f32, [f32; 3])> {
    let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
    let a = &keys[i];
    let hold = Some((i, a.position, a.pitch_yaw_roll, a.fov, a.target_position));
    let Some(b) = keys.get(i + 1) else { return hold };
    if a.interpolation == Interpolation::None || !interpolable(a, b) {
        return hold;
    }
    let pos = match a.interpolation {
        Interpolation::FixedTangent => {
            std::array::from_fn(|c| hermite(a.position[c], a.right_tangent[c], b.position[c], b.left_tangent[c], s))
        }
        Interpolation::Hermite => std::array::from_fn(|c| {
            let v: Vec<f32> = keys.iter().map(|k| k.position[c]).collect();
            hermite(v[i], index_tangent(&v, i), v[i + 1], index_tangent(&v, i + 1), s)
        }),
        _ => lerp3(a.position, b.position, s),
    };
    Some((i, pos, lerp3(a.pitch_yaw_roll, b.pitch_yaw_roll, s), lerp(a.fov, b.fov, s), lerp3(a.target_position, b.target_position, s)))
}

fn camera_custom(keys: &[CameraKey], t: f32, ctx: &Context) -> Option<CameraState> {
    let (i, pos, pyr, fov, target) = camera_key_at(keys, t)?;
    let key = CameraKey { target_position: target, ..keys[i] };
    Some(resolve_camera(&key, pos, pyr, fov, ctx))
}

/// CameraPath: the position on one Catmull-Rom spline through all keys (automatic tangents); angles and fov
/// linear as in `CameraCustom` (the camera strand's reading analysis of the original executable; its quaternion orientation mode and the
/// reparametrisation over three keys are not resolved and not built).
fn camera_path(keys: &[CameraKey], t: f32, ctx: &Context) -> Option<CameraState> {
    let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
    let times: Vec<f32> = keys.iter().map(|k| k.time).collect();
    let channel = |f: &dyn Fn(&CameraKey) -> f32| {
        let v: Vec<f32> = keys.iter().map(f).collect();
        spline(&times, &v, i, s)
    };
    let a = &keys[i];
    let b = keys.get(i + 1).unwrap_or(a);
    let pos = std::array::from_fn(|c| channel(&|k: &CameraKey| k.position[c]));
    Some(resolve_camera(a, pos, lerp3(a.pitch_yaw_roll, b.pitch_yaw_roll, s), lerp(a.fov, b.fov, s), ctx))
}

/// Orbital camera: sits on a sphere of `radius` around the target, `longitude` around +Y (0 = on the +Z side of
/// the target), `latitude` above the horizon, and looks at the target. All values interpolate linearly between keys.
/// Not seen in any TMF file; the angle convention is the natural reading of the field names.
fn camera_orbital(keys: &[OrbitalKey], t: f32, ctx: &Context) -> Option<CameraState> {
    let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
    let a = &keys[i];
    let b = keys.get(i + 1).unwrap_or(a);
    let radius = lerp(a.radius, b.radius, s);
    let (lon, lat) = (lerp(a.longitude, b.longitude, s), lerp(a.latitude, b.latitude, s));
    let mut target = lerp3(a.target_position, b.target_position, s);
    if let (0, Some(p)) = (a.clip_ent_id, ctx.player) {
        target = add(p.position, target);
    }
    let dir = [lon.sin() * lat.cos(), lat.sin(), lon.cos() * lat.cos()];
    let position = [target[0] + radius * dir[0], target[1] + radius * dir[1], target[2] + radius * dir[2]];
    let pitch = dir[1].clamp(-1.0, 1.0).asin();
    let yaw = (-dir[0]).atan2(-dir[2]);
    Some(CameraState {
        position,
        rotation: rotation_from_pyr([pitch, yaw, 0.0]),
        fov: lerp(a.fov, b.fov, s),
        anchor_visible: true,
    })
}

/// Applies anchor (position relative to the car, rotated with it if `anchor_rot`) and target
/// (look at the car plus `target_position`, keeping the key's roll). Anchor/target flags come from the
/// segment's first key.
fn resolve_camera(key: &CameraKey, pos: [f32; 3], pyr: [f32; 3], fov: f32, ctx: &Context) -> CameraState {
    let mut position = pos;
    let mut rotation = rotation_from_pyr(pyr);
    if let (0, Some(p)) = (key.anchor, ctx.player) {
        if key.anchor_rot {
            position = add(p.position, rotate(p.rotation, pos));
            rotation = mul(p.rotation, rotation);
        } else {
            position = add(p.position, pos);
        }
    }
    // As analysis of the original executable: the target point is TargetPosition in the target car's frame
    // (analysis of the original executable with its analysis of the original executable) and the camera looks at it with world up (the key's angles,
    // roll included, are not used); eye on the target gives the identity rotation.
    if let (0, Some(p), true) = (key.target, ctx.player, ctx.follow_targets) {
        let aim = add(p.position, rotate(p.rotation, key.target_position));
        let d = sub(aim, position);
        let len = dot(d, d).sqrt();
        rotation = if len > 1e-4 {
            let d = [d[0] / len, d[1] / len, d[2] / len];
            let pitch = (-d[1]).clamp(-1.0, 1.0).asin();
            let yaw = d[0].atan2(d[2]);
            rotation_from_pyr([pitch, yaw, 0.0])
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
    }
    // Spline overshoot next to a 1 degree key would otherwise reach negative angles; the keys never go below 1.
    CameraState { position, rotation, fov: fov.clamp(1.0, 179.0), anchor_visible: key.anchor_vis }
}

/// Ry(yaw) * Rx(pitch) * Rz(roll) as a quaternion; matches the quaternions stored in CameraPath keys.
pub fn rotation_from_pyr(pyr: [f32; 3]) -> [f32; 4] {
    let axis = |a: usize, angle: f32| {
        let (s, c) = (angle * 0.5).sin_cos();
        let mut q = [0.0, 0.0, 0.0, c];
        q[a] = s;
        q
    };
    mul(mul(axis(1, pyr[1]), axis(0, pyr[0])), axis(2, pyr[2]))
}

/// Inverse of [`rotation_from_pyr`]: pitch, yaw, roll (radians) of a rotation, roll in -pi..pi.
pub fn pyr_from_rotation(q: [f32; 4]) -> [f32; 3] {
    let f = rotate(q, [0.0, 0.0, 1.0]);
    let pitch = (-f[1]).clamp(-1.0, 1.0).asin();
    let yaw = f[0].atan2(f[2]);
    // Remove pitch and yaw to leave the roll about the camera's forward axis.
    let base = rotation_from_pyr([pitch, yaw, 0.0]);
    let inv = [-base[0], -base[1], -base[2], base[3]];
    let r = mul(inv, q);
    let roll = 2.0 * r[2].atan2(r[3]);
    let roll = if roll > std::f32::consts::PI { roll - std::f32::consts::TAU } else if roll < -std::f32::consts::PI { roll + std::f32::consts::TAU } else { roll };
    [pitch, yaw, roll]
}

/// Camera forward (+Z of the camera frame) in world space.
pub fn forward(rotation: [f32; 4]) -> [f32; 3] {
    rotate(rotation, [0.0, 0.0, 1.0])
}

fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let p = mul(mul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [p[0], p[1], p[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Placement key at `t`: linear between keys if `interpolated`, else the last key reached.
pub fn effect_at(effect: &Effect, t: f32) -> Option<EffectKey> {
    let (i, s) = segment(effect.keys.iter().map(|k| k.time), t)?;
    let a = effect.keys[i];
    let Some(b) = effect.keys.get(i + 1).filter(|_| effect.interpolated) else { return Some(a) };
    Some(EffectKey {
        time: t,
        position: [lerp(a.position[0], b.position[0], s), lerp(a.position[1], b.position[1], s)],
        rotation: lerp(a.rotation, b.rotation, s),
        scale: [lerp(a.scale[0], b.scale[0], s), lerp(a.scale[1], b.scale[1], s)],
        opacity: lerp(a.opacity, b.opacity, s),
        depth: lerp(a.depth, b.depth, s),
        unknown: a.unknown,
    })
}

fn overlay<'a>(effect: &Effect, t: f32, track: usize, content: OverlayContent<'a>) -> Option<Overlay<'a>> {
    let k = effect_at(effect, t)?;
    Some(Overlay {
        content,
        position: k.position,
        rotation: k.rotation,
        scale: k.scale,
        opacity: k.opacity,
        depth: k.depth,
        centered: effect.centered,
        track,
    })
}

fn triangles_overlay(tri: &Triangles, t: f32, track: usize) -> Overlay<'_> {
    let n = tri.vertices_per_key;
    let positions = match segment(tri.times.iter().copied(), t) {
        Some((i, s)) if n > 0 => {
            let a = &tri.positions[i * n..(i + 1) * n];
            match tri.positions.get((i + 1) * n..(i + 2) * n) {
                Some(b) => a.iter().zip(b).map(|(p, q)| lerp3(*p, *q, s)).collect(),
                None => a.to_vec(),
            }
        }
        _ => Vec::new(),
    };
    Overlay {
        content: OverlayContent::Triangles { positions, colors: &tri.colors, triangles: &tri.triangles },
        position: [0.0, 0.0],
        rotation: 0.0,
        scale: [1.0, 1.0],
        opacity: 1.0,
        depth: 0.0,
        centered: false,
        track,
    }
}

fn fx_colors(keys: &[FxColorsKey], t: f32) -> Option<FxColorsKey> {
    let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
    let a = keys[i];
    let Some(b) = keys.get(i + 1) else { return Some(a) };
    let p = |x: &tmf_gbx::mediatracker::ColorParams, y: &tmf_gbx::mediatracker::ColorParams| {
        tmf_gbx::mediatracker::ColorParams {
            inverse: lerp(x.inverse, y.inverse, s),
            hue: lerp(x.hue, y.hue, s),
            saturation: lerp(x.saturation, y.saturation, s),
            brightness: lerp(x.brightness, y.brightness, s),
            contrast: lerp(x.contrast, y.contrast, s),
            rgb: lerp3(x.rgb, y.rgb, s),
            unknown: std::array::from_fn(|c| lerp(x.unknown[c], y.unknown[c], s)),
        }
    };
    Some(FxColorsKey {
        time: t,
        intensity: lerp(a.intensity, b.intensity, s),
        blend_z: lerp(a.blend_z, b.blend_z, s),
        distance: lerp(a.distance, b.distance, s),
        far_distance: lerp(a.far_distance, b.far_distance, s),
        near: p(&a.near, &b.near),
        far: p(&a.far, &b.far),
    })
}

/// Game time and its rate at `t`: cubic Hermite through `(time, value)` with the key tangents
/// (value units per second).
fn time_curve(keys: &[tmf_gbx::mediatracker::TimeKey], t: f32) -> Option<(f32, f32)> {
    let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
    let a = keys[i];
    let Some(b) = keys.get(i + 1) else { return Some((a.value, a.tangent)) };
    let dt = b.time - a.time;
    if dt <= 0.0 {
        return Some((a.value, a.tangent));
    }
    let (m0, m1) = (a.tangent * dt, b.tangent * dt);
    let value = hermite(a.value, m0, b.value, m1, s);
    let s2 = s * s;
    let d = (6.0 * s2 - 6.0 * s) * a.value + (3.0 * s2 - 4.0 * s + 1.0) * m0 + (-6.0 * s2 + 6.0 * s) * b.value + (3.0 * s2 - 2.0 * s) * m1;
    Some((value, d / dt))
}

/// Deterministic shake: sums of incommensurate sines at `speed` Hz scaled by `intensity`. The original
/// noise function is unknown; this only gives the same amplitude/frequency character.
pub fn shake_offset(t: f32, intensity: f32, speed: f32) -> ([f32; 3], [f32; 3]) {
    let w = std::f32::consts::TAU * speed.max(0.0) * t;
    let n = |a: f32, b: f32, c: f32| ((w * a + c).sin() + 0.5 * (w * b + 2.0 * c).sin()) / 1.5;
    let amp = intensity * 0.1;
    let offset = [amp * n(1.0, 2.3, 0.1), amp * n(1.3, 2.9, 1.7), amp * n(0.9, 3.1, 2.9)];
    let rot = intensity * 0.01;
    (offset, [rot * n(1.1, 2.7, 0.7), rot * n(0.7, 1.9, 2.3), rot * n(1.7, 3.7, 1.1)])
}

/// Block cell of an environment pack in metres; the values measured from FV instance positions against the map blocks
/// of all stock campaigns.
pub fn cell_size(environment: Option<&str>) -> [f32; 3] {
    match environment {
        Some("Island") => [64.0, 8.0, 64.0],
        Some("Coast") => [16.0, 4.0, 16.0],
        Some("Alpine" | "Speed") => [32.0, 16.0, 32.0],
        _ => [32.0, 8.0, 32.0],
    }
}

/// Block cell of a world position for a grid of `cell` metres (Stadium 32 x 8 x 32, see the environment's
/// collection). Trigger coordinates are in these units.
pub fn cell_of(position: [f32; 3], cell: [f32; 3]) -> [i32; 3] {
    std::array::from_fn(|i| (position[i] / cell[i]).floor() as i32)
}

/// Index of the first clip of `group` whose trigger contains the cell of `position`.
pub fn trigger_at(group: &ClipGroup, position: [f32; 3], cell: [f32; 3]) -> Option<usize> {
    let c = cell_of(position, cell);
    group.triggers.iter().position(|t| t.coords.contains(&c))
}

/// The car as the trigger zones see it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarAt {
    pub position: [f32; 3],
    /// Race time in seconds.
    pub race_s: f32,
    /// Forward speed in km/h.
    pub speed_kmh: f32,
}

/// Which zone fires its clip (analysis of the original executable): the zone the car is in, unless it
/// is the one that fired last. Leaving a zone changes nothing, so it fires again only after another one did.
#[derive(Clone, Debug, Default)]
pub struct TriggerWatcher {
    last: Option<usize>,
    /// Every clip fired in this attempt, for the zone conditions 3 and 6.
    fired: Vec<usize>,
}

impl TriggerWatcher {
    /// Call once per car position update; returns the clip index that starts now.
    pub fn update(&mut self, group: &ClipGroup, car: &CarAt, cell: [f32; 3]) -> Option<usize> {
        let i = trigger_at(group, car.position, cell)?;
        if self.last == Some(i) || !self.condition_ok(&group.triggers[i], car) {
            return None;
        }
        self.last = Some(i);
        if !self.fired.contains(&i) {
            self.fired.push(i);
        }
        Some(i)
    }

    /// analysis of the original executable; an unknown condition never holds.
    fn condition_ok(&self, zone: &ClipTrigger, car: &CarAt) -> bool {
        let v = zone.condition_value;
        let fired = || usize::try_from(v as i64).is_ok_and(|i| self.fired.contains(&i));
        match zone.condition {
            0 => true,
            1 => car.race_s < v,
            2 => car.race_s > v,
            3 => fired(),
            4 => car.speed_kmh < v,
            5 => car.speed_kmh > v,
            6 => !fired(),
            _ => false,
        }
    }

    /// A respawn: the zone that fired last may fire again.
    pub fn forget_last(&mut self) {
        self.last = None;
    }

    /// A new attempt.
    pub fn reset(&mut self) {
        *self = TriggerWatcher::default();
    }
}

#[cfg(test)]
mod tests;
