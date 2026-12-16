//! Serialiser for decoded media clips: the inverse of the reader in [`crate::mediatracker`].
//!
//! Layouts are exactly those the reader accepts (verified on the TMUF GameData challenges; blocks the game's
//! files do not contain follow GBX.NET 2.5.1). Node indices are assigned in file order from `first_node`;
//! node references to ghosts of the surrounding replay must stay below `first_node`.
//!
//! Lookback strings (camera names) are always written as new definitions, which every reader accepts and which
//! leaves the numbering of strings defined earlier in the body untouched. They are appended at the end of the
//! body's table, so nothing after the clip may use back references; a replay's clip is its last chunk.

use std::collections::HashMap;

use crate::gbx::FACADE;
use crate::mediatracker::*;
use crate::{Error, Result};

const EFFECT_SIMI_CLASS: u32 = 0x0701_0000;
const GHOST_CLASS: u32 = 0x0309_2000;

/// Serialised clip node and the first node index after it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipBytes {
    pub bytes: Vec<u8>,
    pub next_node: u32,
}

struct W {
    out: Vec<u8>,
    next_node: u32,
    lookback_started: bool,
    ghost_map: HashMap<u32, u32>,
}

impl W {
    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn bool(&mut self, v: bool) {
        self.u32(u32::from(v));
    }
    fn floats(&mut self, v: &[f32]) {
        for x in v {
            self.f32(*x);
        }
    }
    fn string(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.out.extend_from_slice(s.as_bytes());
    }
    fn count(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn node(&mut self, class: u32) -> u32 {
        let index = self.next_node;
        self.next_node += 1;
        self.u32(index);
        self.u32(class);
        index
    }
    fn facade(&mut self) {
        self.u32(FACADE);
    }
    /// Lookback id as a new string definition (see the module comment).
    fn id(&mut self, name: &str) {
        if !self.lookback_started {
            self.u32(3);
            self.lookback_started = true;
        }
        if name.is_empty() || name.starts_with("#lookback") {
            self.u32(u32::MAX);
        } else if let Some(n) = name.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
            self.u32(n);
        } else {
            self.u32(0x4000_0000);
            self.string(name);
        }
    }

    fn clip_chunks(&mut self, clip: &Clip) -> Result<()> {
        self.u32(0x0307_9004);
        self.u32(u32::MAX);
        self.u32(0x0307_9005);
        self.u32(10);
        self.count(clip.tracks.len());
        for t in &clip.tracks {
            self.node(TRACK);
            self.track_chunks(t)?;
        }
        self.string(&clip.name);
        self.u32(0x0307_9007);
        self.i32(clip.local_player_clip_ent_index);
        self.facade();
        Ok(())
    }

    fn track_chunks(&mut self, t: &Track) -> Result<()> {
        self.u32(0x0307_8001);
        self.string(&t.name);
        self.u32(10);
        self.count(t.blocks.len());
        for b in &t.blocks {
            self.block(b)?;
        }
        self.u32(t.extra[0]);
        self.u32(0x0307_8004);
        self.bool(t.keep_playing);
        self.u32(t.extra[1]);
        self.facade();
        Ok(())
    }

    fn group_chunks(&mut self, g: &ClipGroup) -> Result<()> {
        if g.clips.len() != g.triggers.len() {
            return Err(Error::Format("clip group: clips and triggers differ in number".into()));
        }
        self.u32(0x0307_A003);
        self.u32(10);
        self.count(g.clips.len());
        for c in &g.clips {
            self.node(CLIP);
            self.clip_chunks(c)?;
        }
        self.count(g.triggers.len());
        for t in &g.triggers {
            for u in t.unknown {
                self.u32(u);
            }
            self.u32(t.condition);
            self.f32(t.condition_value);
            self.count(t.coords.len());
            for c in &t.coords {
                for v in c {
                    self.i32(*v);
                }
            }
        }
        self.facade();
        Ok(())
    }

    fn effect(&mut self, e: &Effect) {
        self.node(EFFECT_SIMI_CLASS);
        self.u32(0x0701_0005);
        self.count(e.keys.len());
        for k in &e.keys {
            self.floats(&[k.time, k.position[0], k.position[1], k.rotation, k.scale[0], k.scale[1], k.opacity, k.depth]);
            self.floats(&k.unknown);
        }
        self.bool(e.centered);
        self.u32(e.color_blend_mode);
        self.bool(e.continuous);
        self.bool(e.interpolated);
        self.facade();
    }

    fn file_ref(&mut self, f: &FileRef) {
        self.out.push(f.version);
        if f.version >= 3 {
            self.out.extend_from_slice(&f.checksum.unwrap_or([0; 32]));
        }
        self.string(&f.path);
        if (!f.path.is_empty() && f.version >= 1) || f.version >= 3 {
            self.string(&f.locator_url);
        }
    }

    fn camera_key(&mut self, k: &CameraKey, path: bool) {
        self.f32(k.time);
        if !path {
            self.u32(match k.interpolation {
                Interpolation::None => 0,
                Interpolation::Hermite => 1,
                Interpolation::Linear => 2,
                Interpolation::FixedTangent => 3,
                Interpolation::Other(v) => v,
            });
            self.u32(0);
            self.u32(0);
        }
        self.floats(&k.position);
        self.floats(&k.pitch_yaw_roll);
        self.f32(k.fov);
        self.bool(k.anchor_rot);
        self.i32(k.anchor);
        self.bool(k.anchor_vis);
        self.i32(k.target);
        self.floats(&k.target_position);
        if path {
            self.f32(k.weight);
            self.floats(&k.orientation);
        } else {
            self.floats(&k.left_tangent);
            self.floats(&k.right_tangent);
        }
    }

    fn triangles(&mut self, t: &Triangles) -> Result<()> {
        if t.positions.len() != t.times.len() * t.vertices_per_key {
            return Err(Error::Format("triangles: position count does not match keys".into()));
        }
        self.u32(0x0302_9001);
        self.count(t.times.len());
        self.floats(&t.times);
        self.count(t.times.len());
        self.count(t.vertices_per_key);
        for p in &t.positions {
            self.floats(p);
        }
        self.count(t.colors.len());
        for c in &t.colors {
            self.floats(c);
        }
        self.count(t.triangles.len());
        for tri in &t.triangles {
            for v in tri {
                self.u32(*v);
            }
        }
        for u in t.unknown {
            self.u32(u);
        }
        Ok(())
    }

    fn block(&mut self, b: &Block) -> Result<()> {
        // A ghost block's own node index is written first; ghost nodes need their mapping below.
        self.node(b.class_id());
        match b {
            Block::CameraCustom { keys } => {
                self.u32(0x030A_2005);
                self.count(keys.len());
                for k in keys {
                    self.camera_key(k, false);
                }
            }
            Block::CameraPath { keys } => {
                self.u32(0x030A_1002);
                self.count(keys.len());
                for k in keys {
                    self.camera_key(k, true);
                }
            }
            Block::CameraGame { start, end, camera, clip_ent_id } => {
                self.u32(0x0308_4003);
                self.f32(*start);
                self.f32(*end);
                self.id(camera);
                self.i32(*clip_ent_id);
            }
            Block::Fade { keys, color, unknown } => {
                self.u32(0x030A_B000);
                self.count(keys.len());
                for k in keys {
                    self.f32(k.time);
                    self.f32(k.opacity);
                }
                self.floats(color);
                self.f32(*unknown);
            }
            Block::Text { text, effect, color } => {
                self.u32(0x030A_8001);
                self.string(text);
                self.effect(effect);
                self.u32(0x030A_8002);
                self.floats(color);
            }
            Block::Image { effect, image } => {
                self.u32(0x030A_5000);
                self.effect(effect);
                self.file_ref(image);
            }
            Block::Triangles2D(t) | Block::Triangles3D(t) => self.triangles(t)?,
            Block::Trails { start, end } => {
                self.u32(0x030A_9000);
                self.floats(&[*start, *end]);
            }
            Block::FxBlurMotion { start, end } => {
                self.u32(0x0308_2000);
                self.floats(&[*start, *end]);
            }
            Block::Shake { keys } => {
                self.u32(0x030A_4000);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.intensity, k.speed]);
                }
            }
            Block::MusicEffect { keys } => {
                self.u32(0x030A_6001);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.music_volume, k.sound_volume]);
                }
            }
            Block::FxColors { keys } => {
                self.u32(0x0308_0003);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.intensity, k.blend_z, k.distance, k.far_distance]);
                    for p in [&k.near, &k.far] {
                        self.floats(&[p.inverse, p.hue, p.saturation, p.brightness, p.contrast]);
                        self.floats(&p.rgb);
                        self.floats(&p.unknown);
                    }
                }
            }
            Block::Time { keys } => {
                self.u32(0x0308_5000);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.value, k.tangent]);
                }
            }
            Block::Ghost { start, end, ghost_node, inline, offset, ghost_raw } => {
                self.u32(0x030E_5001);
                self.floats(&[*start, *end]);
                if *inline {
                    let new = self.node(GHOST_CLASS);
                    self.ghost_map.insert(*ghost_node, new);
                    self.out.extend_from_slice(ghost_raw);
                } else if *ghost_node == u32::MAX {
                    self.u32(u32::MAX);
                } else {
                    let n = self.ghost_map.get(ghost_node).copied().unwrap_or(*ghost_node);
                    self.u32(n);
                }
                self.f32(*offset);
            }
            Block::CameraOrbital { keys } => {
                self.u32(0x030A_3001);
                self.u32(0);
                self.count(keys.len());
                for k in keys {
                    self.f32(k.time);
                    self.out.push(k.marker);
                    self.floats(&[k.radius, k.longitude, k.latitude]);
                    self.floats(&k.target_position);
                    self.floats(&[k.fov, k.min_render_distance, k.max_render_distance]);
                    self.i32(k.clip_ent_id);
                }
            }
            Block::Sound(s) => self.sound(s),
            Block::FxBloom { keys } => {
                self.u32(0x0308_3001);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.intensity, k.sensitivity]);
                }
            }
            Block::FxBlurDepth { keys } => {
                self.u32(0x0308_1001);
                self.count(keys.len());
                for k in keys {
                    self.f32(k.time);
                    self.f32(k.lens_size);
                    self.bool(k.force_focus);
                    self.f32(k.focus_z);
                }
            }
            Block::Stereo3d { keys } => {
                self.u32(0x0302_4000);
                self.count(keys.len());
                for k in keys {
                    self.floats(&[k.time, k.up_to_max, k.screen_distance]);
                }
            }
        }
        self.facade();
        Ok(())
    }

    fn sound(&mut self, s: &Sound) {
        let keys = |w: &mut W, keys: &[SoundKey]| {
            w.count(keys.len());
            for k in keys {
                w.floats(&[k.time, k.volume, k.pan]);
            }
        };
        for c in &s.chunks {
            match c {
                SoundChunk::V0 { start, end, unknown, keys: k } => {
                    self.u32(0x030A_7000);
                    self.floats(&[*start, *end]);
                    self.u32(*unknown);
                    keys(self, k);
                }
                SoundChunk::File { chunk, version, lead, path, locator_url, extra, keys: k } => {
                    self.u32(*chunk);
                    self.u32(*version);
                    let mut lead = lead.clone();
                    lead.resize(29, 0);
                    self.out.extend_from_slice(&lead);
                    self.string(path);
                    self.string(locator_url);
                    if let Some(e) = extra {
                        self.u32(*e);
                    }
                    keys(self, k);
                }
                SoundChunk::Play { play_count, looping } => {
                    self.u32(0x030A_7002);
                    self.u32(*play_count);
                    self.bool(*looping);
                }
                SoundChunk::Play2 { unknown, play_count, looping, flag } => {
                    self.u32(0x030A_7003);
                    self.u32(*unknown);
                    self.u32(*play_count);
                    self.bool(*looping);
                    self.bool(*flag);
                }
            }
        }
    }
}

fn writer(first_node: u32, lookback_started: bool) -> W {
    W { out: Vec::new(), next_node: first_node, lookback_started, ghost_map: HashMap::new() }
}

/// Clip as an inline node (`u32 index, u32 class, chunks, FACADE`) for the media chunk of a challenge or the clip
/// chunk of a replay. `lookback_started`: an id was already written earlier in the same body.
pub fn write_clip_node(clip: &Clip, first_node: u32, lookback_started: bool) -> Result<ClipBytes> {
    let mut w = writer(first_node, lookback_started);
    w.node(CLIP);
    w.clip_chunks(clip)?;
    Ok(ClipBytes { bytes: w.out, next_node: w.next_node })
}

/// Clip group as an inline node.
pub fn write_group_node(group: &ClipGroup, first_node: u32, lookback_started: bool) -> Result<ClipBytes> {
    let mut w = writer(first_node, lookback_started);
    w.node(CLIP_GROUP);
    w.group_chunks(group)?;
    Ok(ClipBytes { bytes: w.out, next_node: w.next_node })
}

/// A complete `.Clip.Gbx` file (root = the clip, LZO-compressed body, no header chunks).
pub fn write_clip_file(clip: &Clip) -> Result<Vec<u8>> {
    let mut w = writer(1, false);
    w.clip_chunks(clip)?;
    let packed = lzokay_native::compress(&w.out).map_err(|e| Error::Format(format!("LZO: {e:?}")))?;
    let mut f = Vec::new();
    f.extend_from_slice(b"GBX");
    f.extend_from_slice(&6u16.to_le_bytes());
    f.extend_from_slice(b"BUCR");
    f.extend_from_slice(&CLIP.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&w.next_node.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&(w.out.len() as u32).to_le_bytes());
    f.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    f.extend_from_slice(&packed);
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gbx;

    pub(super) fn sample() -> Clip {
        let key = |t: f32| CameraKey {
            time: t,
            interpolation: Interpolation::FixedTangent,
            position: [1.0 + t, 2.0, 3.0],
            pitch_yaw_roll: [0.1, 0.2, 0.3],
            fov: 70.0,
            anchor: 0,
            anchor_rot: true,
            anchor_vis: true,
            target: -1,
            target_position: [0.5, 0.0, 0.0],
            left_tangent: [1.0, 0.0, 0.0],
            right_tangent: [2.0, 0.0, 0.0],
            weight: 1.0,
            ..Default::default()
        };
        let fx = EffectKey { time: 1.0, position: [0.1, 0.2], rotation: 0.3, scale: [1.0, 2.0], opacity: 0.5, depth: 0.25, unknown: [0.0; 4] };
        let effect = Effect { keys: vec![fx, EffectKey { time: 3.0, ..fx }], centered: true, color_blend_mode: 2, continuous: false, interpolated: true };
        let params = ColorParams { inverse: 0.1, hue: 0.2, saturation: 1.1, brightness: 0.3, contrast: 0.4, rgb: [1.0, 0.9, 0.8], unknown: [0.0; 4] };
        Clip {
            name: "Test clip".into(),
            local_player_clip_ent_index: -1,
            tracks: vec![
                Track {
                    name: "Cameras".into(),
                    keep_playing: true,
                    extra: [0xCCCC_CCCC, 0],
                    blocks: vec![
                        Block::CameraCustom { keys: vec![key(0.0), key(2.0)] },
                        Block::CameraGame { start: 2.0, end: 4.0, camera: "Behind".into(), clip_ent_id: -1 },
                        Block::CameraOrbital {
                            keys: vec![OrbitalKey { time: 0.5, marker: 3, radius: 10.0, longitude: 1.0, latitude: 0.5, target_position: [1.0, 2.0, 3.0], fov: 60.0, min_render_distance: 0.5, max_render_distance: 1000.0, clip_ent_id: -1 }],
                        },
                    ],
                },
                Track {
                    name: "Effects".into(),
                    keep_playing: false,
                    extra: [0, 0],
                    blocks: vec![
                        Block::Fade { keys: vec![FadeKey { time: 0.0, opacity: 1.0 }, FadeKey { time: 1.0, opacity: 0.0 }], color: [0.0; 3], unknown: 1.0 },
                        Block::Text { text: "$oHello".into(), effect: effect.clone(), color: [1.0, 0.5, 0.0] },
                        Block::Image { effect, image: FileRef { version: 3, path: "Media\\a.tga".into(), locator_url: "http://x".into(), checksum: Some([7; 32]) } },
                        Block::Shake { keys: vec![ShakeKey { time: 0.0, intensity: 1.0, speed: 2.0 }] },
                        Block::MusicEffect { keys: vec![MusicKey { time: 0.0, music_volume: 0.5, sound_volume: 1.0 }] },
                        Block::FxColors { keys: vec![FxColorsKey { time: 0.0, intensity: 1.0, blend_z: 0.5, distance: 10.0, far_distance: 100.0, near: params, far: params }] },
                        Block::Time { keys: vec![TimeKey { time: 0.0, value: 0.0, tangent: 1.0 }, TimeKey { time: 2.0, value: 1.0, tangent: 0.5 }] },
                        Block::Trails { start: 0.0, end: 1.0 },
                        Block::FxBlurMotion { start: 0.5, end: 1.5 },
                        Block::FxBloom { keys: vec![BloomKey { time: 0.0, intensity: 0.3, sensitivity: 0.6 }] },
                        Block::FxBlurDepth { keys: vec![BlurDepthKey { time: 0.0, lens_size: 0.2, force_focus: true, focus_z: 12.0 }] },
                        Block::Stereo3d { keys: vec![StereoKey { time: 0.0, up_to_max: 0.1, screen_distance: 2.0 }] },
                        Block::Triangles2D(Triangles {
                            times: vec![0.0, 1.0],
                            vertices_per_key: 3,
                            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
                            colors: vec![[1.0, 0.0, 0.0, 1.0]; 3],
                            triangles: vec![[0, 1, 2]],
                            unknown: [1, 2, 3, 4, 5, 6, 7],
                        }),
                        Block::Sound(Sound {
                            chunks: vec![
                                SoundChunk::File { chunk: 0x030A_7004, version: 3, lead: vec![0; 29], path: "Media/a.wav".into(), locator_url: String::new(), extra: Some(0), keys: vec![SoundKey { time: 1.0, volume: 0.5, pan: 0.0 }, SoundKey { time: 3.0, volume: 1.0, pan: -1.0 }] },
                                SoundChunk::Play { play_count: 2, looping: true },
                            ],
                        }),
                        Block::Ghost { start: 0.0, end: 5.0, ghost_node: 1, inline: false, offset: 0.25, ghost_raw: Vec::new() },
                    ],
                },
            ],
        }
    }

    #[test]
    fn clip_file_round_trips() {
        let clip = sample();
        let bytes = write_clip_file(&clip).unwrap();
        let gbx = Gbx::parse(&bytes).unwrap();
        assert_eq!(gbx.header.class_id, CLIP);
        let back = crate::media_clips(&bytes).unwrap().root.unwrap();
        assert_eq!(back, clip);
        assert_eq!(write_clip_file(&back).unwrap(), bytes);
    }

    #[test]
    fn clip_node_round_trips_inside_a_body() {
        let clip = sample();
        let out = write_clip_node(&clip, 5, true).unwrap();
        let mut body = vec![0xAA; 7];
        let at = body.len();
        body.extend_from_slice(&out.bytes);
        let back = decode_clip_at(&body, at).unwrap();
        assert_eq!(back, clip);
        assert!(out.next_node > 5 + clip.tracks.len() as u32);
    }

    #[test]
    fn unresolved_camera_names_are_written_empty() {
        let mut clip = sample();
        clip.tracks[0].blocks[1] = Block::CameraGame { start: 0.0, end: 1.0, camera: "#lookback9".into(), clip_ent_id: -1 };
        let out = write_clip_node(&clip, 1, true).unwrap();
        let back = decode_clip_at(&out.bytes, 0).unwrap();
        assert!(matches!(&back.tracks[0].blocks[1], Block::CameraGame { camera, .. } if camera.is_empty()));
    }

    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gbx")) {
                out.push(p);
            }
        }
    }

    fn same(a: &Clip, b: &Clip, f: &std::path::Path) {
        assert_eq!((&a.name, a.tracks.len()), (&b.name, b.tracks.len()), "{}", f.display());
        for (ta, tb) in a.tracks.iter().zip(&b.tracks) {
            assert_eq!((&ta.name, ta.keep_playing, ta.extra, ta.blocks.len()), (&tb.name, tb.keep_playing, tb.extra, tb.blocks.len()), "{}", f.display());
            for (ba, bb) in ta.blocks.iter().zip(&tb.blocks) {
                // Inline ghosts get new node indices.
                let norm = |b: &Block| match b {
                    Block::Ghost { inline: true, ghost_node, .. } => {
                        let mut b = b.clone();
                        if let Block::Ghost { ghost_node: n, .. } = &mut b {
                            *n = 0;
                        }
                        let _ = ghost_node;
                        b
                    }
                    _ => b.clone(),
                };
                assert_eq!(norm(ba), norm(bb), "{} track {}", f.display(), ta.name);
            }
        }
    }

    /// Every clip of GameData written and decoded again must equal the decoded original.
    #[test]
    #[ignore = "needs the TMUF GameData folder"]
    fn game_data_clips_round_trip() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let mut files = Vec::new();
        walk(&tmf_paths::game_dir_of(&packs).join("GameData"), &mut files);
        let (mut clips, mut groups, mut ghosts) = (0, 0, 0);
        for f in files {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            let Ok(m) = crate::media_clips(&bytes) else { continue };
            let singles = [&m.intro, &m.podium, &m.root, &m.replay].into_iter().flatten();
            let grouped = [&m.in_game, &m.end_race].into_iter().flatten().flat_map(|g| &g.clips);
            for c in singles.chain(grouped) {
                clips += 1;
                ghosts += c.tracks.iter().flat_map(|t| &t.blocks).filter(|b| matches!(b, Block::Ghost { inline: true, .. })).count();
                let out = write_clip_node(c, 100, true).unwrap();
                same(&decode_clip_at(&out.bytes, 0).unwrap(), c, &f);
                let file = write_clip_file(c).unwrap();
                same(&crate::media_clips(&file).unwrap().root.unwrap(), c, &f);
            }
            for g in [&m.in_game, &m.end_race].into_iter().flatten() {
                groups += 1;
                let out = write_group_node(g, 100, true).unwrap();
                let r = crate::mediatracker::decode_group_at(&out.bytes, 0).unwrap();
                assert_eq!(r.triggers, g.triggers, "{}", f.display());
                assert_eq!(r.clips.len(), g.clips.len());
                for (a, b) in r.clips.iter().zip(&g.clips) {
                    same(a, b, &f);
                }
            }
        }
        println!("{clips} clips ({ghosts} with inline ghosts), {groups} groups");
        assert!(clips > 1000);
    }
}
