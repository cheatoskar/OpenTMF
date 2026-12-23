//! Editing operations on decoded clips: the building blocks of the replay editor's timeline.
//! They keep clips well formed (keys sorted, ranges non-empty) and never touch other tracks.

use tmf_gbx::mediatracker::{
    Block, BloomKey, BlurDepthKey, CameraKey, Clip, ColorParams, Effect, EffectKey, FadeKey, FileRef, FxColorsKey, Interpolation, MusicKey, OrbitalKey,
    ShakeKey, Sound, SoundChunk, SoundKey, StereoKey, TimeKey, Track, Triangles,
};

use crate::{CameraState, pyr_from_rotation};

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
    let params = ColorParams { inverse: 0.0, hue: 0.0, saturation: 1.0, brightness: 0.0, contrast: 0.0, rgb: [1.0; 3], unknown: [0.0; 4] };
    match kind {
        BlockKind::CameraCustom => Block::CameraCustom { keys: vec![cam(start, false), cam(end, false)] },
        BlockKind::CameraPath => Block::CameraPath { keys: vec![cam(start, true), cam(end, true)] },
        BlockKind::CameraGame => Block::CameraGame { start, end, camera: "Behind".into(), clip_ent_id: -1 },
        BlockKind::CameraOrbital => {
            let key = |time| OrbitalKey { time, marker: 0, radius: 10.0, longitude: 0.0, latitude: 0.3, target_position: [0.0; 3], fov: 70.0, min_render_distance: 0.5, max_render_distance: 5000.0, clip_ent_id: 0 };
            Block::CameraOrbital { keys: vec![key(start), key(end)] }
        }
        BlockKind::Fade => Block::Fade { keys: vec![FadeKey { time: start, opacity: 1.0 }, FadeKey { time: end, opacity: 0.0 }], color: [0.0; 3], unknown: 1.0 },
        BlockKind::Text => Block::Text { text: "Text".into(), effect: effect(start, end), color: [1.0; 3] },
        BlockKind::Image => Block::Image {
            effect: effect(start, end),
            image: FileRef { version: 2, path: String::new(), locator_url: String::new(), checksum: None },
        },
        BlockKind::Shake => Block::Shake { keys: vec![ShakeKey { time: start, intensity: 1.0, speed: 1.0 }, ShakeKey { time: end, intensity: 1.0, speed: 1.0 }] },
        BlockKind::MusicEffect => Block::MusicEffect {
            keys: vec![MusicKey { time: start, music_volume: 1.0, sound_volume: 1.0 }, MusicKey { time: end, music_volume: 1.0, sound_volume: 1.0 }],
        },
        BlockKind::Colors => {
            let key = |time| FxColorsKey { time, intensity: 1.0, blend_z: 0.5, distance: 10.0, far_distance: 100.0, near: params, far: params };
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

/// Insert for blocks other than cameras: a key at `t` with the values of key `from` (the original copies
/// the edit values the inspector shows). `None` for blocks without keys of their own and for `t` outside the block.
pub fn insert_key_copy(b: &mut Block, t: f32, from: usize) -> Option<usize> {
    fn put<K: Clone>(keys: &mut Vec<K>, time: fn(&mut K) -> &mut f32, t: f32, from: usize) -> Option<usize> {
        let mut k = keys.get(from).or(keys.last())?.clone();
        *time(&mut k) = t;
        let i = keys.iter_mut().position(|x| *time(x) > t).unwrap_or(keys.len());
        keys.insert(i, k);
        Some(i)
    }
    let (a, z) = b.range();
    if t < a || t > z {
        return None;
    }
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => put(keys, |k| &mut k.time, t, from),
        Block::Fade { keys, .. } => put(keys, |k| &mut k.time, t, from),
        Block::Text { effect, .. } | Block::Image { effect, .. } => put(&mut effect.keys, |k| &mut k.time, t, from),
        Block::Shake { keys } => put(keys, |k| &mut k.time, t, from),
        Block::MusicEffect { keys } => put(keys, |k| &mut k.time, t, from),
        Block::FxColors { keys } => put(keys, |k| &mut k.time, t, from),
        Block::Time { keys } => put(keys, |k| &mut k.time, t, from),
        Block::CameraOrbital { keys } => put(keys, |k| &mut k.time, t, from),
        Block::FxBloom { keys } => put(keys, |k| &mut k.time, t, from),
        Block::FxBlurDepth { keys } => put(keys, |k| &mut k.time, t, from),
        Block::Stereo3d { keys } => put(keys, |k| &mut k.time, t, from),
        Block::Sound(s) => s.chunks.iter_mut().find_map(|c| match c {
            SoundChunk::File { keys, .. } | SoundChunk::V0 { keys, .. } => put(keys, |k| &mut k.time, t, from),
            _ => None,
        }),
        // The corners stand where they are at that time (analysis of the original executable).
        Block::Triangles2D(tri) | Block::Triangles3D(tri) => {
            let i = tri.times.iter().position(|x| *x > t).unwrap_or(tri.times.len());
            let n = tri.vertices_per_key;
            let a = i.checked_sub(1)?;
            let b = i.min(tri.times.len() - 1);
            let span = tri.times[b] - tri.times[a];
            let s = if span > 0.0 { (t - tri.times[a]) / span } else { 0.0 };
            let (p, q) = (tri.positions.get(a * n..(a + 1) * n)?, tri.positions.get(b * n..(b + 1) * n)?);
            let row: Vec<[f32; 3]> = p.iter().zip(q).map(|(p, q)| [0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * s)).collect();
            tri.positions.splice(i * n..i * n, row);
            tri.times.insert(i, t);
            Some(i)
        }
        Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. } => None,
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
