//! Editing operations on decoded clips: the building blocks of the replay editor's timeline.
//! They keep clips well formed (keys sorted, ranges non-empty) and never touch other tracks.

use tmf_gbx::mediatracker::{
    Block, BloomKey, BlurDepthKey, CameraKey, Clip, ColorParams, Effect, EffectKey, FadeKey, FileRef, FxColorsKey, Interpolation, MusicKey, OrbitalKey,
    ShakeKey, Sound, SoundChunk, SoundKey, StereoKey, TimeKey, Track, Triangles,
};

use crate::{CameraState, effect_at, fx_colors, interpolable, linear_keys, lerp, lerp3, pyr_from_rotation, segment, time_curve};

/// Camera of a new game camera block: the one the player drives with.
pub const DEFAULT_CAMERA: &str = "<Default>";

/// Kinds of block the editor can create.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    CameraCustom,
    CameraPath,
    CameraGame,
    CameraOrbital,
    Fade,
    Text,
    Image,
    Shake,
    MusicEffect,
    Colors,
    Bloom,
    DepthOfField,
    MotionBlur,
    Trails,
    Time,
    Sound,
    Stereo3d,
    Triangles2D,
}

impl BlockKind {
    pub const ALL: [BlockKind; 18] = [
        BlockKind::CameraCustom,
        BlockKind::CameraPath,
        BlockKind::CameraGame,
        BlockKind::CameraOrbital,
        BlockKind::Fade,
        BlockKind::Text,
        BlockKind::Image,
        BlockKind::Shake,
        BlockKind::MusicEffect,
        BlockKind::Colors,
        BlockKind::Bloom,
        BlockKind::DepthOfField,
        BlockKind::MotionBlur,
        BlockKind::Trails,
        BlockKind::Time,
        BlockKind::Sound,
        BlockKind::Stereo3d,
        BlockKind::Triangles2D,
    ];

    pub fn name(self) -> &'static str {
        new_block(self, 0.0, 1.0).kind()
    }

    /// Msgid of the block class name the MediaTracker shows (`|MediaTrack|...` in the language files).
    pub fn msgid(self) -> &'static str {
        match self {
            BlockKind::CameraCustom => "|MediaTrack|Camera custom",
            BlockKind::CameraPath => "|MediaTrack|Camera path",
            BlockKind::CameraGame => "|MediaTrack|Camera race",
            BlockKind::CameraOrbital => "|MediaTrack|Camera Orbital",
            BlockKind::Fade => "|MediaTrack|Transition Fade",
            BlockKind::Text => "|MediaTrack|Text",
            BlockKind::Image => "|MediaTrack|Image",
            BlockKind::Shake => "|MediaTrack|Camera effect shake",
            BlockKind::MusicEffect => "|MediaTrack|Music volume",
            BlockKind::Colors => "|MediaTrack|Fx Colors",
            BlockKind::Bloom => "|MediaTrack|Fx Bloom",
            BlockKind::DepthOfField => "|MediaTrack|Fx Blur Depth",
            BlockKind::MotionBlur => "|MediaTrack|Fx Motion blur",
            BlockKind::Trails => "|MediaTrack|Trails",
            BlockKind::Time => "|MediaTrack|Time",
            BlockKind::Sound => "|MediaTrack|Sound",
            BlockKind::Stereo3d => "|MediaTrack|3dStereo",
            BlockKind::Triangles2D => "|MediaTrack|Triangles2D",
        }
    }

    pub fn is_camera(self) -> bool {
        matches!(self, BlockKind::CameraCustom | BlockKind::CameraPath | BlockKind::CameraGame | BlockKind::CameraOrbital)
    }

    /// Kind of an existing block (`None` for the 3D triangles, which the editor cannot create).
    pub fn of(b: &Block) -> Option<BlockKind> {
        BlockKind::ALL.into_iter().find(|k| std::mem::discriminant(&new_block(*k, 0.0, 1.0)) == std::mem::discriminant(b))
    }
}

/// Entries of the original's "New Track : Block type" popup in a replay, in its order (reference image
/// `08-neues-element-dialog-zweispaltig.png`).
pub const ADD_TRACK_KINDS: [BlockKind; 13] = [
    BlockKind::Triangles2D,
    BlockKind::Shake,
    BlockKind::Fade,
    BlockKind::Trails,
    BlockKind::MotionBlur,
    BlockKind::DepthOfField,
    BlockKind::Bloom,
    BlockKind::Colors,
    BlockKind::Stereo3d,
    BlockKind::MusicEffect,
    BlockKind::Text,
    BlockKind::Image,
    BlockKind::Sound,
];

/// Kinds a clip holds at most once: they leave the popup once inserted (reference agent's notes on 08/09).
pub fn once_per_clip(k: BlockKind) -> bool {
    matches!(
        k,
        BlockKind::Trails | BlockKind::MotionBlur | BlockKind::DepthOfField | BlockKind::Bloom | BlockKind::Colors | BlockKind::Stereo3d | BlockKind::MusicEffect
    )
}

/// Kinds offered when adding a track to `clip`. Draft: camera kinds are offered only while no track holds a camera
/// (the reference clip had camera tracks and its popup listed none), at the top since their place is unknown.
pub fn add_track_kinds(clip: &Clip) -> Vec<BlockKind> {
    let present: Vec<BlockKind> = clip.tracks.iter().flat_map(|t| &t.blocks).filter_map(BlockKind::of).collect();
    let cams = if present.iter().any(|k| k.is_camera()) { Vec::new() } else { vec![BlockKind::CameraGame, BlockKind::CameraCustom, BlockKind::CameraPath, BlockKind::CameraOrbital] };
    cams.into_iter().chain(ADD_TRACK_KINDS.into_iter().filter(|k| !(once_per_clip(*k) && present.contains(k)))).collect()
}

/// Kinds "Insert block" offers for a track: a track holds one block family (`AllowInsertBlockClassIdInTrack`), so
/// cameras for a camera track, else the track's own kind; an empty track offers what adding a track offers.
pub fn insert_kinds(clip: &Clip, track: usize) -> Vec<BlockKind> {
    let Some(first) = clip.tracks.get(track).and_then(|t| t.blocks.first()).and_then(BlockKind::of) else { return add_track_kinds(clip) };
    if first.is_camera() { vec![BlockKind::CameraGame, BlockKind::CameraCustom, BlockKind::CameraPath, BlockKind::CameraOrbital] } else { vec![first] }
}

/// Calls `f` for every time value of a block (keys, start, end).
fn for_each_time(b: &mut Block, f: &mut dyn FnMut(&mut f32)) {
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::CameraGame { start, end, .. } | Block::Trails { start, end } | Block::FxBlurMotion { start, end } => {
            f(start);
            f(end);
        }
        Block::Ghost { start, end, .. } => {
            f(start);
            f(end);
        }
        Block::Fade { keys, .. } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::Text { effect, .. } | Block::Image { effect, .. } => effect.keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::Triangles2D(t) | Block::Triangles3D(t) => t.times.iter_mut().for_each(f),
        Block::Shake { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::MusicEffect { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::FxColors { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::Time { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::CameraOrbital { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::FxBloom { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::FxBlurDepth { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::Stereo3d { keys } => keys.iter_mut().for_each(|k| f(&mut k.time)),
        Block::Sound(s) => {
            for c in &mut s.chunks {
                match c {
                    SoundChunk::V0 { start, end, keys, .. } => {
                        f(start);
                        f(end);
                        keys.iter_mut().for_each(|k| f(&mut k.time));
                    }
                    SoundChunk::File { keys, .. } => keys.iter_mut().for_each(|k| f(&mut k.time)),
                    _ => {}
                }
            }
        }
    }
}

/// Moves a block along the timeline by `dt` seconds (clamped so it starts at 0 or later).
pub fn shift(b: &mut Block, dt: f32) {
    let dt = dt.max(-b.range().0);
    for_each_time(b, &mut |t| *t += dt);
}

/// Maps the block's time range onto `[start, end]` (end at least 0.05 s after start); a block that is a single
/// instant moves to `start`.
pub fn retime(b: &mut Block, start: f32, end: f32) {
    let (a, z) = b.range();
    let end = end.max(start + 0.05);
    for_each_time(b, &mut |t| *t = if z > a { start + (*t - a) * (end - start) / (z - a) } else { start });
}

/// Key sorted into the block at `t`; `state` fills position, angles and field of view. Returns the key index.
pub fn insert_camera_key(b: &mut Block, t: f32, state: &CameraState) -> Option<usize> {
    let mut key = camera_key(t, state);
    let keys = match b {
        Block::CameraCustom { keys } => {
            key.orientation = [0.0; 4];
            keys
        }
        Block::CameraPath { keys } => keys,
        _ => return None,
    };
    if let Some(i) = keys.iter().position(|k| (k.time - t).abs() < 1e-3) {
        keys[i] = CameraKey { interpolation: keys[i].interpolation, ..key };
        return Some(i);
    }
    let i = keys.iter().position(|k| k.time > t).unwrap_or(keys.len());
    keys.insert(i, key);
    Some(i)
}

/// A world-space camera key (no anchor, no target) from an evaluated or recorded camera.
pub fn camera_key(t: f32, state: &CameraState) -> CameraKey {
    CameraKey {
        time: t,
        interpolation: Interpolation::Hermite,
        position: state.position,
        pitch_yaw_roll: pyr_from_rotation(state.rotation),
        fov: state.fov,
        anchor_rot: false,
        anchor: -1,
        anchor_vis: state.anchor_visible,
        target: -1,
        target_position: [0.0; 3],
        left_tangent: [0.0; 3],
        right_tangent: [0.0; 3],
        weight: 1.0,
        orientation: state.rotation,
    }
}

/// Removes key `i`; a block keeps at least one key (returns `false` then).
pub fn remove_key(b: &mut Block, i: usize) -> bool {
    fn rm<T>(keys: &mut Vec<T>, i: usize) -> bool {
        if keys.len() > 1 && i < keys.len() {
            keys.remove(i);
            true
        } else {
            false
        }
    }
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => rm(keys, i),
        Block::Fade { keys, .. } => rm(keys, i),
        Block::Text { effect, .. } | Block::Image { effect, .. } => rm(&mut effect.keys, i),
        Block::Shake { keys } => rm(keys, i),
        Block::MusicEffect { keys } => rm(keys, i),
        Block::FxColors { keys } => rm(keys, i),
        Block::Time { keys } => rm(keys, i),
        Block::CameraOrbital { keys } => rm(keys, i),
        Block::FxBloom { keys } => rm(keys, i),
        Block::FxBlurDepth { keys } => rm(keys, i),
        Block::Stereo3d { keys } => rm(keys, i),
        Block::Triangles2D(t) | Block::Triangles3D(t) => {
            let n = t.vertices_per_key;
            let done = rm(&mut t.times, i);
            if done {
                t.positions.drain(i * n..((i + 1) * n).min(t.positions.len()));
            }
            done
        }
        _ => false,
    }
}

fn effect(start: f32, end: f32) -> Effect {
    let key = |time, opacity| EffectKey { time, position: [0.0, 0.0], rotation: 0.0, scale: [1.0, 1.0], opacity, depth: 0.5, unknown: [0.0; 4] };
    Effect { keys: vec![key(start, 1.0), key(end, 1.0)], centered: true, color_blend_mode: 0, continuous: false, interpolated: true }
}

/// A new block of `kind` on `[start, start + len]` with neutral values.
pub fn new_block(kind: BlockKind, start: f32, len: f32) -> Block {
    let end = start + len.max(0.05);
    let cam = |t, path: bool| CameraKey {
        time: t,
        interpolation: Interpolation::Hermite,
        position: [0.0, 0.0, 0.0],
        pitch_yaw_roll: [0.0; 3],
        fov: 70.0,
        anchor: -1,
        target: -1,
        anchor_vis: true,
        weight: 1.0,
        orientation: if path { [0.0, 0.0, 0.0, 1.0] } else { [0.0; 4] },
        ..Default::default()
    };
    let params = ColorParams { inverse: 0.0, hue: 0.0, saturation: 0.0, brightness: 0.0, contrast: 0.0, rgb: [1.0; 3], unknown: [1.0, 1.0, 1.0, 0.0] };
    match kind {
        BlockKind::CameraCustom => Block::CameraCustom { keys: vec![cam(start, false), cam(end, false)] },
        BlockKind::CameraPath => Block::CameraPath { keys: vec![cam(start, true), cam(end, true)] },
        BlockKind::CameraGame => Block::CameraGame { start, end, camera: DEFAULT_CAMERA.into(), clip_ent_id: -1 },
        BlockKind::CameraOrbital => {
            let key = |time| OrbitalKey { time, marker: 0, radius: 10.0, longitude: 0.0, latitude: 0.3, target_position: [0.0; 3], fov: 70.0, min_render_distance: 0.5, max_render_distance: 5000.0, clip_ent_id: 0 };
            Block::CameraOrbital { keys: vec![key(start), key(end)] }
        }
        BlockKind::Fade => Block::Fade { keys: vec![FadeKey { time: start, opacity: 1.0 }, FadeKey { time: end, opacity: 0.0 }], color: [0.0; 3], unknown: 1.0 },
        // Reference `mediatracker/19`: a new text reads "...".
        BlockKind::Text => Block::Text { text: "...".into(), effect: effect(start, end), color: [1.0; 3] },
        BlockKind::Image => Block::Image {
            effect: effect(start, end),
            image: FileRef { version: 2, path: String::new(), locator_url: String::new(), checksum: None },
        },
        BlockKind::Shake => Block::Shake { keys: vec![ShakeKey { time: start, intensity: 1.0, speed: 1.0 }, ShakeKey { time: end, intensity: 1.0, speed: 1.0 }] },
        BlockKind::MusicEffect => Block::MusicEffect {
            keys: vec![MusicKey { time: start, music_volume: 1.0, sound_volume: 1.0 }, MusicKey { time: end, music_volume: 1.0, sound_volume: 1.0 }],
        },
        BlockKind::Colors => {
            // analysis of the original executable.
            let key = |time| FxColorsKey { time, intensity: 1.0, blend_z: 0.0, distance: 100.0, far_distance: 1000.0, near: params, far: params };
            Block::FxColors { keys: vec![key(start), key(end)] }
        }
        BlockKind::Bloom => Block::FxBloom {
            keys: vec![BloomKey { time: start, intensity: 0.0, sensitivity: 0.0 }, BloomKey { time: end, intensity: 0.0, sensitivity: 0.0 }],
        },
        BlockKind::DepthOfField => Block::FxBlurDepth {
            keys: vec![
                BlurDepthKey { time: start, lens_size: 1.5, force_focus: false, focus_z: 20.0 },
                BlurDepthKey { time: end, lens_size: 1.5, force_focus: false, focus_z: 20.0 },
            ],
        },
        BlockKind::MotionBlur => Block::FxBlurMotion { start, end },
        BlockKind::Trails => Block::Trails { start, end },
        BlockKind::Time => Block::Time { keys: vec![TimeKey { time: start, value: start, tangent: 1.0 }, TimeKey { time: end, value: end, tangent: 1.0 }] },
        BlockKind::Sound => Block::Sound(Sound {
            chunks: vec![
                SoundChunk::File {
                    chunk: 0x030A_7004,
                    version: 3,
                    lead: vec![0; 29],
                    path: String::new(),
                    locator_url: String::new(),
                    extra: Some(0),
                    keys: vec![SoundKey { time: start, volume: 1.0, pan: 0.0 }, SoundKey { time: end, volume: 1.0, pan: 0.0 }],
                },
                SoundChunk::Play { play_count: 1, looping: false },
            ],
        }),
        BlockKind::Stereo3d => Block::Stereo3d {
            keys: vec![StereoKey { time: start, up_to_max: 0.05, screen_distance: 8.0 }, StereoKey { time: end, up_to_max: 0.05, screen_distance: 8.0 }],
        },
        // The trailing words are the draw plane of the editor (mode, normal, point; analysis of the original executable).
        BlockKind::Triangles2D => Block::Triangles2D(Triangles {
            times: vec![start, end],
            vertices_per_key: 0,
            positions: Vec::new(),
            colors: Vec::new(),
            triangles: Vec::new(),
            unknown: [1, 0, 0, 1.0f32.to_bits(), 0, 0, 0],
        }),
    }
}

/// `b` with one key at `t` holding the values in force there (the blocks' `GetValue`). `None` for blocks without keys.
pub fn at(b: &Block, t: f32) -> Option<Block> {
    match b {
        Block::CameraCustom { keys } => camera_at(keys, t).map(|k| Block::CameraCustom { keys: vec![k] }),
        Block::CameraPath { keys } => camera_at(keys, t).map(|k| Block::CameraPath { keys: vec![k] }),
        Block::Fade { keys, color, unknown } => {
            let opacity = linear_keys(keys, t, |k| k.time, |k| k.opacity)?;
            Some(Block::Fade { keys: vec![FadeKey { time: t, opacity }], color: *color, unknown: *unknown })
        }
        Block::Text { text, effect, color } => {
            let key = EffectKey { time: t, ..effect_at(effect, t)? };
            Some(Block::Text { text: text.clone(), effect: Effect { keys: vec![key], ..effect.clone() }, color: *color })
        }
        Block::Image { effect, image } => {
            let key = EffectKey { time: t, ..effect_at(effect, t)? };
            Some(Block::Image { effect: Effect { keys: vec![key], ..effect.clone() }, image: image.clone() })
        }
        Block::Shake { keys } => {
            let v = |f: fn(&ShakeKey) -> f32| linear_keys(keys, t, |k| k.time, f);
            Some(Block::Shake { keys: vec![ShakeKey { time: t, intensity: v(|k| k.intensity)?, speed: v(|k| k.speed)? }] })
        }
        Block::MusicEffect { keys } => {
            let v = |f: fn(&MusicKey) -> f32| linear_keys(keys, t, |k| k.time, f);
            Some(Block::MusicEffect { keys: vec![MusicKey { time: t, music_volume: v(|k| k.music_volume)?, sound_volume: v(|k| k.sound_volume)? }] })
        }
        Block::FxColors { keys } => fx_colors(keys, t).map(|k| Block::FxColors { keys: vec![FxColorsKey { time: t, ..k }] }),
        Block::Time { keys } => time_curve(keys, t).map(|(value, tangent)| Block::Time { keys: vec![TimeKey { time: t, value, tangent }] }),
        Block::CameraOrbital { keys } => {
            let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
            let (a, z) = (&keys[i], keys.get(i + 1).unwrap_or(&keys[i]));
            let key = OrbitalKey {
                time: t,
                radius: lerp(a.radius, z.radius, s),
                longitude: lerp(a.longitude, z.longitude, s),
                latitude: lerp(a.latitude, z.latitude, s),
                target_position: lerp3(a.target_position, z.target_position, s),
                fov: lerp(a.fov, z.fov, s),
                ..*a
            };
            Some(Block::CameraOrbital { keys: vec![key] })
        }
        Block::FxBloom { keys } => {
            let v = |f: fn(&BloomKey) -> f32| linear_keys(keys, t, |k| k.time, f);
            Some(Block::FxBloom { keys: vec![BloomKey { time: t, intensity: v(|k| k.intensity)?, sensitivity: v(|k| k.sensitivity)? }] })
        }
        Block::FxBlurDepth { keys } => {
            let (i, s) = segment(keys.iter().map(|k| k.time), t)?;
            let (a, z) = (&keys[i], keys.get(i + 1).unwrap_or(&keys[i]));
            let key = BlurDepthKey { time: t, lens_size: lerp(a.lens_size, z.lens_size, s), force_focus: a.force_focus, focus_z: lerp(a.focus_z, z.focus_z, s) };
            Some(Block::FxBlurDepth { keys: vec![key] })
        }
        Block::Stereo3d { keys } => {
            let v = |f: fn(&StereoKey) -> f32| linear_keys(keys, t, |k| k.time, f);
            Some(Block::Stereo3d { keys: vec![StereoKey { time: t, up_to_max: v(|k| k.up_to_max)?, screen_distance: v(|k| k.screen_distance)? }] })
        }
        Block::Sound(s) => {
            let keys = s.keys();
            let v = |f: fn(&SoundKey) -> f32| linear_keys(keys, t, |k| k.time, f);
            let key = SoundKey { time: t, volume: v(|k| k.volume)?, pan: v(|k| k.pan)? };
            let mut one = s.clone();
            for c in &mut one.chunks {
                if let SoundChunk::File { keys, .. } | SoundChunk::V0 { keys, .. } = c {
                    *keys = vec![key];
                }
            }
            Some(Block::Sound(one))
        }
        Block::Triangles2D(tri) => triangles_at(tri, t).map(Block::Triangles2D),
        Block::Triangles3D(tri) => triangles_at(tri, t).map(Block::Triangles3D),
        Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. } => None,
    }
}

fn camera_at(keys: &[CameraKey], t: f32) -> Option<CameraKey> {
    let (i, position, pitch_yaw_roll, fov, target_position) = crate::camera_key_at(keys, t)?;
    Some(CameraKey { time: t, position, pitch_yaw_roll, fov, target_position, ..keys[i] })
}

/// The corners stand where they are at that time (analysis of the original executable).
fn triangles_at(tri: &Triangles, t: f32) -> Option<Triangles> {
    let (i, s) = segment(tri.times.iter().copied(), t)?;
    let n = tri.vertices_per_key;
    let p = tri.positions.get(i * n..(i + 1) * n)?;
    let q = tri.positions.get((i + 1) * n..(i + 2) * n).unwrap_or(p);
    Some(Triangles { times: vec![t], positions: p.iter().zip(q).map(|(p, q)| lerp3(*p, *q, s)).collect(), ..tri.clone() })
}

/// Insert for blocks other than cameras: a key at `t` with the values the inspector shows there. `None` for blocks
/// without keys of their own and for `t` outside the block.
pub fn insert_key(b: &mut Block, t: f32) -> Option<usize> {
    let (a, z) = b.range();
    if t < a || t > z {
        return None;
    }
    let key = at(b, t)?;
    put_key(b, &key)
}

/// Sorts the only key of `one` into `b`, a block of the same kind.
fn put_key(b: &mut Block, one: &Block) -> Option<usize> {
    fn put<K: Clone>(keys: &mut Vec<K>, from: &[K], time: fn(&K) -> f32) -> Option<usize> {
        let k = from.first()?.clone();
        let i = keys.iter().position(|x| time(x) > time(&k)).unwrap_or(keys.len());
        keys.insert(i, k);
        Some(i)
    }
    match (b, one) {
        (Block::CameraCustom { keys }, Block::CameraCustom { keys: k }) | (Block::CameraPath { keys }, Block::CameraPath { keys: k }) => put(keys, k, |k| k.time),
        (Block::Fade { keys, .. }, Block::Fade { keys: k, .. }) => put(keys, k, |k| k.time),
        (Block::Text { effect, .. }, Block::Text { effect: k, .. }) | (Block::Image { effect, .. }, Block::Image { effect: k, .. }) => {
            put(&mut effect.keys, &k.keys, |k| k.time)
        }
        (Block::Shake { keys }, Block::Shake { keys: k }) => put(keys, k, |k| k.time),
        (Block::MusicEffect { keys }, Block::MusicEffect { keys: k }) => put(keys, k, |k| k.time),
        (Block::FxColors { keys }, Block::FxColors { keys: k }) => put(keys, k, |k| k.time),
        (Block::Time { keys }, Block::Time { keys: k }) => put(keys, k, |k| k.time),
        (Block::CameraOrbital { keys }, Block::CameraOrbital { keys: k }) => put(keys, k, |k| k.time),
        (Block::FxBloom { keys }, Block::FxBloom { keys: k }) => put(keys, k, |k| k.time),
        (Block::FxBlurDepth { keys }, Block::FxBlurDepth { keys: k }) => put(keys, k, |k| k.time),
        (Block::Stereo3d { keys }, Block::Stereo3d { keys: k }) => put(keys, k, |k| k.time),
        (Block::Sound(s), Block::Sound(k)) => s.chunks.iter_mut().find_map(|c| match c {
            SoundChunk::File { keys, .. } | SoundChunk::V0 { keys, .. } => put(keys, k.keys(), |k| k.time),
            _ => None,
        }),
        (Block::Triangles2D(tri), Block::Triangles2D(k)) | (Block::Triangles3D(tri), Block::Triangles3D(k)) => {
            let i = put(&mut tri.times, &k.times, |t| *t)?;
            let at = i * tri.vertices_per_key;
            tri.positions.splice(at..at, k.positions.iter().copied());
            Some(i)
        }
        _ => None,
    }
}

/// `Cut` of a block (analysis of the original executable for the effect blocks): only `[from, to]` stays; a cut end gets a key with the value in
/// force there. `false`: nothing is left.
pub fn cut(b: &mut Block, from: f32, to: f32) -> bool {
    let (a, z) = b.range();
    if z < from || a > to {
        return false;
    }
    match b {
        Block::CameraGame { start, end, .. } | Block::Trails { start, end } | Block::FxBlurMotion { start, end } | Block::Ghost { start, end, .. } => {
            *start = start.max(from);
            *end = end.min(to);
            return true;
        }
        _ => {}
    }
    if let Block::CameraCustom { keys } = b {
        cut_custom(keys, from, to);
        return true;
    }
    let first = (a < from).then(|| at(b, from)).flatten();
    let last = (z > to).then(|| at(b, to)).flatten();
    let inside = |t: f32| (from..=to).contains(&t);
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => keys.retain(|k| inside(k.time)),
        Block::Fade { keys, .. } => keys.retain(|k| inside(k.time)),
        Block::Text { effect, .. } | Block::Image { effect, .. } => effect.keys.retain(|k| inside(k.time)),
        Block::Shake { keys } => keys.retain(|k| inside(k.time)),
        Block::MusicEffect { keys } => keys.retain(|k| inside(k.time)),
        Block::FxColors { keys } => keys.retain(|k| inside(k.time)),
        Block::Time { keys } => keys.retain(|k| inside(k.time)),
        Block::CameraOrbital { keys } => keys.retain(|k| inside(k.time)),
        Block::FxBloom { keys } => keys.retain(|k| inside(k.time)),
        Block::FxBlurDepth { keys } => keys.retain(|k| inside(k.time)),
        Block::Stereo3d { keys } => keys.retain(|k| inside(k.time)),
        Block::Sound(s) => {
            for c in &mut s.chunks {
                match c {
                    SoundChunk::File { keys, .. } => keys.retain(|k| inside(k.time)),
                    SoundChunk::V0 { start, end, keys, .. } => {
                        *start = start.max(from);
                        *end = end.min(to);
                        keys.retain(|k| inside(k.time));
                    }
                    _ => {}
                }
            }
        }
        Block::Triangles2D(tri) | Block::Triangles3D(tri) => {
            let n = tri.vertices_per_key;
            let keep: Vec<usize> = (0..tri.times.len()).filter(|&i| inside(tri.times[i])).collect();
            tri.positions = keep.iter().flat_map(|&i| tri.positions[i * n..(i + 1) * n].to_vec()).collect();
            tri.times = keep.iter().map(|&i| tri.times[i]).collect();
        }
        Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. } => {}
    }
    for k in [first, last].into_iter().flatten() {
        put_key(b, &k);
    }
    true
}

/// analysis of the original executable: the path stays, with its tangents written down in every key.
/// A block without a key outside is left alone.
fn cut_custom(keys: &mut Vec<CameraKey>, from: f32, to: f32) {
    let inside = |k: &CameraKey| (from..=to).contains(&k.time);
    if keys.iter().all(inside) {
        return;
    }
    let old = keys.clone();
    for (i, k) in keys.iter_mut().enumerate() {
        if i > 0 {
            k.left_tangent = segment_tangents(&old, i - 1).1;
        }
        if i + 1 < old.len() {
            k.right_tangent = segment_tangents(&old, i).0;
        }
        k.interpolation = Interpolation::FixedTangent;
    }
    for t in [from, to] {
        if keys[0].time < t && t < keys[keys.len() - 1].time && keys.iter().all(|k| k.time != t) {
            insert_custom(keys, t);
        }
    }
    keys.retain(inside);
}

/// analysis of the original executable: tangents at the two ends of the segment from key `i`, in segment units.
fn segment_tangents(keys: &[CameraKey], i: usize) -> ([f32; 3], [f32; 3]) {
    let (a, b) = (&keys[i], &keys[i + 1]);
    let blends = |a: &CameraKey, b: &CameraKey| a.interpolation != Interpolation::None && b.interpolation != Interpolation::None && interpolable(a, b);
    if !blends(a, b) {
        return ([0.0; 3], [0.0; 3]);
    }
    let slope = |a: &CameraKey, b: &CameraKey, f: f32| std::array::from_fn(|c| (b.position[c] - a.position[c]) * f);
    let start = match a.interpolation {
        Interpolation::FixedTangent => a.right_tangent,
        Interpolation::Hermite if i > 0 && blends(&keys[i - 1], b) => slope(&keys[i - 1], b, 0.5),
        _ => slope(a, b, 1.0),
    };
    let end = match b.interpolation {
        Interpolation::FixedTangent => b.left_tangent,
        Interpolation::Hermite if keys.get(i + 2).is_some_and(|n| blends(b, n)) => slope(a, &keys[i + 2], 0.5),
        _ => slope(a, b, 1.0),
    };
    (start, end)
}

/// analysis of the original executable between two keys of fixed tangents: the new key takes the slope of the path, and the
/// tangents beside it shrink to the shorter segments.
fn insert_custom(keys: &mut Vec<CameraKey>, t: f32) {
    let Some((i, s)) = segment(keys.iter().map(|k| k.time), t) else { return };
    let (Some(mut new), Some(b)) = (camera_at(keys, t), keys.get(i + 1).copied()) else { return };
    let a = keys[i];
    if interpolable(&a, &b) {
        let slope: [f32; 3] = std::array::from_fn(|c| {
            6.0 * (s - s * s) * (b.position[c] - a.position[c]) + (3.0 * s * s - 4.0 * s + 1.0) * a.right_tangent[c] + (3.0 * s * s - 2.0 * s) * b.left_tangent[c]
        });
        (new.left_tangent, new.right_tangent) = (slope.map(|v| v * s), slope.map(|v| v * (1.0 - s)));
        keys[i].right_tangent = a.right_tangent.map(|v| v * s);
        keys[i + 1].left_tangent = b.left_tangent.map(|v| v * (1.0 - s));
    }
    keys.insert(i + 1, new);
}

/// The block's end moves to `to` (analysis of the original executable, the last block of a track that keeps
/// playing): its last key again at the new end.
pub fn extend(b: &mut Block, to: f32) {
    let (_, z) = b.range();
    if to <= z {
        return;
    }
    match b {
        Block::CameraGame { end, .. } | Block::Trails { end, .. } | Block::FxBlurMotion { end, .. } | Block::Ghost { end, .. } => *end = to,
        _ => {
            if let Some(mut k) = at(b, z) {
                for_each_time(&mut k, &mut |t| *t = to);
                put_key(b, &k);
            }
        }
    }
}

/// Corners of key `key`.
pub fn corners(t: &Triangles, key: usize) -> &[[f32; 3]] {
    let n = t.vertices_per_key;
    t.positions.get(key * n..(key + 1) * n).unwrap_or(&[])
}

/// Adds a corner at `p` in every key; returns its index.
pub fn add_corner(t: &mut Triangles, p: [f32; 3], color: [f32; 4]) -> usize {
    let n = t.vertices_per_key;
    for key in (0..t.times.len()).rev() {
        t.positions.insert((key + 1) * n, p);
    }
    t.colors.push(color);
    t.vertices_per_key = n + 1;
    n
}

/// Removes corners from every key together with the triangles that use them (analysis of the original executable).
pub fn remove_corners(t: &mut Triangles, gone: &[usize]) {
    let n = t.vertices_per_key;
    let stays = |i: usize| !gone.contains(&i);
    let mut i = 0;
    t.positions.retain(|_| {
        i += 1;
        stays((i - 1) % n)
    });
    let mut i = 0;
    t.colors.retain(|_| {
        i += 1;
        stays(i - 1)
    });
    t.triangles.retain(|c| c.iter().all(|&i| stays(i as usize)));
    for i in t.triangles.iter_mut().flatten() {
        *i -= gone.iter().filter(|&&g| g < *i as usize).count() as u32;
    }
    t.vertices_per_key = (0..n).filter(|&i| stays(i)).count();
}

/// Appends an empty track; returns its index.
pub fn add_track(clip: &mut Clip, name: &str) -> usize {
    clip.tracks.push(Track { name: name.into(), keep_playing: false, blocks: Vec::new(), extra: [0, 0] });
    clip.tracks.len() - 1
}

/// Inserts a block into a track, ordered by start time; returns its index.
pub fn add_block(clip: &mut Clip, track: usize, block: Block) -> Option<usize> {
    let t = clip.tracks.get_mut(track)?;
    let start = block.range().0;
    let i = t.blocks.iter().position(|b| b.range().0 > start).unwrap_or(t.blocks.len());
    t.blocks.insert(i, block);
    Some(i)
}

pub fn remove_block(clip: &mut Clip, track: usize, block: usize) -> Option<Block> {
    let t = clip.tracks.get_mut(track)?;
    (block < t.blocks.len()).then(|| t.blocks.remove(block))
}

/// Moves a block by `dt` seconds and re-sorts the track; returns the block's new index.
pub fn move_block(clip: &mut Clip, track: usize, block: usize, dt: f32) -> Option<usize> {
    let mut b = remove_block(clip, track, block)?;
    shift(&mut b, dt);
    add_block(clip, track, b)
}

/// Moves a block to another track (same time range); returns its index there.
pub fn move_to_track(clip: &mut Clip, from: usize, block: usize, to: usize) -> Option<usize> {
    if to >= clip.tracks.len() {
        return None;
    }
    let b = remove_block(clip, from, block)?;
    add_block(clip, to, b)
}

pub fn remove_track(clip: &mut Clip, track: usize) -> bool {
    if track < clip.tracks.len() {
        clip.tracks.remove(track);
        true
    } else {
        false
    }
}

/// Smallest value of `clip.duration()` the editor offers as timeline length, in seconds.
pub fn timeline_length(clip: &Clip) -> f32 {
    clip.duration().max(10.0)
}

/// Moves key `i` alone; key 0 and the last key are the block's start and end (dragging in the time line).
pub fn set_key_time(b: &mut Block, i: usize, t: f32) -> bool {
    let times = crate::overview::key_times(b);
    let Some(&old) = times.get(i) else { return false };
    // Keys dragged onto a neighbour share its time; the n-th key of that time is the one meant.
    let mut skip = times[..i].iter().filter(|x| **x == old).count();
    let mut done = false;
    for_each_time(b, &mut |x| {
        if !done && *x == old {
            if skip == 0 {
                *x = t;
                done = true;
            } else {
                skip -= 1;
            }
        }
    });
    done
}

/// Time span block `bi` may occupy without touching its neighbours: end of the previous block (or 0) and start of
/// the next one (or infinity). The original clamps key and block drags to this span.
pub fn free_span(track: &Track, bi: usize) -> (f32, f32) {
    let lo = bi.checked_sub(1).and_then(|p| track.blocks.get(p)).map_or(0.0, |b| b.range().1);
    let hi = track.blocks.get(bi + 1).map_or(f32::INFINITY, |b| b.range().0);
    (lo, hi)
}

/// The MediaTracker refuses a block whose start or end lies inside an existing block of the track.
pub fn can_insert(track: &Track, start: f32, end: f32) -> bool {
    !track.blocks.iter().any(|b| {
        let (a, z) = b.range();
        (a..=z).contains(&start) || (a..=z).contains(&end)
    })
}
