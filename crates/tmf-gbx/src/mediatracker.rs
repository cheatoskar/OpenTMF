//! MediaTracker inventory (read-only) of clips in challenges, replays and `.Clip.Gbx` files:
//! `CGameCtnMediaClipGroup` -> `CGameCtnMediaClip` -> `CGameCtnMediaTrack` -> `CGameCtnMediaBlock*`.
//!
//! Clip nodes sit behind non-skippable chunks of the challenge/replay whose layouts differ between
//! versions, so nodes are found by their inline header (`u32 node index`, `u32 class id`, first chunk id)
//! the way [`crate::challenge`] locates its chunk. Nesting follows file order: a track belongs to the
//! last clip, a block to the last track. Each inventory node records the chunk ids of its own class seen up
//! to the next media node; unknown block classes are kept with their ids.
//!
//! [`media_clips`] decodes the contents (clips, tracks, block keys, trigger zones) sequentially from the
//! challenge's media chunk; [`decode_block_at`]/[`decode_clip_at`] decode single nodes found by the inventory.

use crate::{Error, Gbx};

pub const CLIP_GROUP: u32 = 0x0307_A000;
pub const CLIP: u32 = 0x0307_9000;
pub const TRACK: u32 = 0x0307_8000;

/// Block classes of TMF (and later ids that a TMF file cannot contain but are cheap to name).
const BLOCK_CLASSES: &[(u32, &str)] = &[
    (0x0302_4000, "CGameCtnMediaBlock3dStereo"),
    (0x0302_9000, "CGameCtnMediaBlockTriangles"),
    (0x0304_B000, "CGameCtnMediaBlockTriangles2D"),
    (0x0304_C000, "CGameCtnMediaBlockTriangles3D"),
    (0x0308_0000, "CGameCtnMediaBlockFxColors"),
    (0x0308_1000, "CGameCtnMediaBlockFxBlurDepth"),
    (0x0308_2000, "CGameCtnMediaBlockFxBlurMotion"),
    (0x0308_3000, "CGameCtnMediaBlockFxBloom"),
    (0x0308_4000, "CGameCtnMediaBlockCameraGame"),
    (0x0308_5000, "CGameCtnMediaBlockTime"),
    (0x030A_1000, "CGameCtnMediaBlockCameraPath"),
    (0x030A_2000, "CGameCtnMediaBlockCameraCustom"),
    (0x030A_3000, "CGameCtnMediaBlockCameraOrbital"),
    // GBX.NET writes the orbital camera under this id; a TMF file may use either.
    (0x030A_0000, "CGameCtnMediaBlockCameraOrbital"),
    (0x030A_4000,"CGameCtnMediaBlockCameraEffectShake"),
    (0x030A_5000, "CGameCtnMediaBlockImage"),
    (0x030A_6000, "CGameCtnMediaBlockMusicEffect"),
    (0x030A_7000, "CGameCtnMediaBlockSound"),
    (0x030A_8000, "CGameCtnMediaBlockText"),
    (0x030A_9000, "CGameCtnMediaBlockTrails"),
    (0x030A_B000, "CGameCtnMediaBlockTransitionFade"),
    (0x030E_5000, "CGameCtnMediaBlockGhost"),
];

/// Classes nested inside blocks (ghost block) that must not count as unknown blocks.
const NESTED_NON_BLOCKS: &[u32] = &[0x0303_F000, 0x0309_2000, 0x0304_3000, 0x0309_3000];

pub fn class_name(class: u32) -> Option<&'static str> {
    match class {
        CLIP_GROUP => Some("CGameCtnMediaClipGroup"),
        CLIP => Some("CGameCtnMediaClip"),
        TRACK => Some("CGameCtnMediaTrack"),
        _ => BLOCK_CLASSES.iter().find(|(id, _)| *id == class).map(|(_, n)| *n),
    }
}

pub fn is_known_block(class: u32) -> bool {
    BLOCK_CLASSES.iter().any(|(id, _)| *id == class)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaBlock {
    pub class_id: u32,
    /// False for a class not in the known block list (payload skipped, ids kept).
    pub known: bool,
    /// Offset of the node header in the body it was found in.
    pub offset: usize,
    pub chunk_ids: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaTrack {
    pub offset: usize,
    pub chunk_ids: Vec<u32>,
    pub blocks: Vec<MediaBlock>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaClip {
    pub offset: usize,
    pub chunk_ids: Vec<u32>,
    pub tracks: Vec<MediaTrack>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaInventory {
    pub clip_groups: usize,
    pub clips: Vec<MediaClip>,
    /// Blocks/tracks found before any track/clip header (should stay 0).
    pub orphans: usize,
}

impl MediaInventory {
    pub fn tracks(&self) -> impl Iterator<Item = &MediaTrack> {
        self.clips.iter().flat_map(|c| c.tracks.iter())
    }

    pub fn blocks(&self) -> impl Iterator<Item = &MediaBlock> {
        self.tracks().flat_map(|t| t.blocks.iter())
    }

    fn merge(&mut self, other: MediaInventory) {
        self.clip_groups += other.clip_groups;
        self.clips.extend(other.clips);
        self.orphans += other.orphans;
    }
}

/// Inventory of a whole GBX file. A replay's embedded challenge GBX is included.
pub fn media_inventory(bytes: &[u8]) -> Result<MediaInventory, Error> {
    let gbx = Gbx::parse(bytes)?;
    let root = normalize(gbx.header.class_id);
    let mut inv = scan_body(&gbx.body, gbx.header.num_nodes, root);
    for at in embedded_gbx_offsets(&gbx.body) {
        if let Ok(inner) = Gbx::parse(&gbx.body[at..]) {
            let class = normalize(inner.header.class_id);
            inv.merge(scan_body(&inner.body, inner.header.num_nodes, class));
        }
    }
    Ok(inv)
}

/// Old class ids of the media nodes (tracks up to game version 0.1.9) and the current ones, from the class id table of
/// the exe. A chunk keeps its number: 0x24061001 is chunk 0x03078001.
const OLD_CLASSES: &[(u32, u32)] = &[
    (0x2400_3000, 0x0304_3000),
    (0x2403_F000, 0x0309_3000),
    (0x2407_E000, 0x0309_3000),
    (0x2406_1000, TRACK),
    (0x2406_6000, 0x0308_5000),
    (0x2406_7000, 0x030A_2000),
    (0x2406_8000, 0x030A_8000),
    (0x2406_B000, 0x0308_2000),
    (0x2406_D000, 0x0308_4000),
    (0x2406_F000, 0x030A_7000),
    (0x2407_5000, 0x030A_9000),
    (0x2407_6000, CLIP),
    (0x2407_7000, CLIP_GROUP),
    (0x2408_1000, 0x030A_5000),
    (0x2408_8000, 0x030A_4000),
];

fn normalize(id: u32) -> u32 {
    if id >> 20 != 0x240 {
        return id;
    }
    match OLD_CLASSES.iter().find(|(old, _)| *old == id & 0xFFFF_F000) {
        Some((_, new)) => new | (id & 0xFFF),
        None => (id & 0x000F_FFFF) | 0x0300_0000,
    }
}

fn embedded_gbx_offsets(body: &[u8]) -> Vec<usize> {
    body.windows(6)
        .enumerate()
        .filter(|(_, w)| &w[..3] == b"GBX" && u16::from_le_bytes([w[3], w[4]]) == 6 && w[5] == b'B')
        .map(|(i, _)| i)
        .collect()
}

#[derive(Clone, Copy)]
struct Header {
    offset: usize,
    data: usize,
    class: u32,
}

/// Scans a node body. `root_class` is the class of the body itself (a `.Clip.Gbx` has no inline header).
pub fn scan_body(body: &[u8], num_nodes: u32, root_class: u32) -> MediaInventory {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let max_index = num_nodes.clamp(1, 0x10_0000);
    let mut headers = Vec::new();
    if is_media(root_class) {
        headers.push(Header { offset: 0, data: 0, class: root_class });
    }
    let mut in_track = false;
    let mut at = 0;
    while at + 12 <= body.len() {
        let (Some(index), Some(raw), Some(first)) = (word(at), word(at + 4), word(at + 8)) else { break };
        let class = normalize(raw);
        let plausible_index = (1..=max_index).contains(&index) || index == 0;
        let chunk_like = first == crate::gbx::FACADE || first >> 24 == 0x03 || first >> 20 == 0x240;
        let hit = plausible_index
            && chunk_like
            && (is_media(class)
                || (in_track
                    && class >> 24 == 0x03
                    && class & 0xFFF == 0
                    && class & 0x000F_F000 != 0
                    && !NESTED_NON_BLOCKS.contains(&class)
                    && normalize(first) & 0xFFFF_F000 == class));
        if hit {
            in_track = match class {
                TRACK => true,
                CLIP | CLIP_GROUP => false,
                _ => in_track,
            };
            headers.push(Header { offset: at, data: at + 8, class });
            at += 8;
        } else {
            at += 1;
        }
    }

    let mut inv = MediaInventory::default();
    for (i, h) in headers.iter().enumerate() {
        let end = headers.get(i + 1).map_or(body.len(), |n| n.offset);
        let chunk_ids = own_chunk_ids(body, h.data, end, h.class);
        match h.class {
            CLIP_GROUP => inv.clip_groups += 1,
            CLIP => inv.clips.push(MediaClip { offset: h.offset, chunk_ids, tracks: Vec::new() }),
            TRACK => match inv.clips.last_mut() {
                Some(c) => c.tracks.push(MediaTrack { offset: h.offset, chunk_ids, blocks: Vec::new() }),
                None => inv.orphans += 1,
            },
            class => match inv.clips.last_mut().and_then(|c| c.tracks.last_mut()) {
                Some(t) => t.blocks.push(MediaBlock { class_id: class, known: is_known_block(class), offset: h.offset, chunk_ids }),
                None => inv.orphans += 1,
            },
        }
    }
    inv
}

fn is_media(class: u32) -> bool {
    matches!(class, CLIP_GROUP | CLIP | TRACK) || is_known_block(class)
}

/// Triangles2D/3D write the chunks of their base class `CGameCtnMediaBlockTriangles`.
fn parent_class(class: u32) -> u32 {
    match class {
        0x0304_B000 | 0x0304_C000 => 0x0302_9000,
        _ => class,
    }
}

/// Chunk ids `class | 0x000..0x0FF` (or of the parent class) in `body[from..to]`, in order of first appearance.
fn own_chunk_ids(body: &[u8], from: usize, to: usize, class: u32) -> Vec<u32> {
    let mut ids = Vec::new();
    let to = to.min(body.len());
    let mut at = from;
    while at + 4 <= to {
        let w = u32::from_le_bytes(body[at..at + 4].try_into().unwrap());
        let n = normalize(w);
        if (n & 0xFFFF_F000 == class || n & 0xFFFF_F000 == parent_class(class)) && n & 0xF00 == 0 {
            if !ids.contains(&n) {
                ids.push(n);
            }
            at += 4;
        } else {
            at += 1;
        }
    }
    ids
}

// Decoding of clip contents. Layouts verified on the TMUF GameData challenges
//; field names follow GBX.NET where it names them.

/// Clips of one GBX file: the challenge's media chunk (0x03043021 or 0x03043049) or the root of a `.Clip.Gbx`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaClips {
    pub intro: Option<Clip>,
    pub podium: Option<Clip>,
    pub in_game: Option<ClipGroup>,
    pub end_race: Option<ClipGroup>,
    /// Root clip of a `.Clip.Gbx` file.
    pub root: Option<Clip>,
    /// A replay's own clip (replay chunk 0x03093015), e.g. ghost blocks referring to the replay's ghosts.
    pub replay: Option<Clip>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipGroup {
    /// Parallel to `triggers`.
    pub clips: Vec<Clip>,
    pub triggers: Vec<ClipTrigger>,
}

/// In-game trigger zone of one clip: block cells in block units of the environment's grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTrigger {
    pub coords: Vec<[i32; 3]>,
    /// 0 none, 1/2 race time below/above, 3 clip already fired, 4/5 speed below/above, 6 clip not fired yet.
    pub condition: u32,
    pub condition_value: f32,
    /// `[-1, -1, -1, 0]` in all GameData files.
    pub unknown: [u32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub name: String,
    pub tracks: Vec<Track>,
    /// Chunk 0x03079007; -1 in all GameData files.
    pub local_player_clip_ent_index: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub name: String,
    /// Chunk 0x03078004: the last state of the track stays active after its last block.
    pub keep_playing: bool,
    pub blocks: Vec<Block>,
    /// Unused words of chunks 0x03078001 (uninitialised memory, 0xCCCCCCCC, in GameData) and 0x03078004;
    /// kept so that a rewrite reproduces the file.
    pub extra: [u32; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interpolation {
    None,
    #[default]
    Hermite,
    Linear,
    FixedTangent,
    Other(u32),
}

impl Interpolation {
    fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::None,
            1 => Self::Hermite,
            2 => Self::Linear,
            3 => Self::FixedTangent,
            v => Self::Other(v),
        }
    }
}

/// Camera key of CameraCustom (0x030A2005, 96 bytes) and CameraPath (0x030A1002, 80 bytes).
/// `anchor`/`target`: -1 none, 0 local player; `target_position` is an offset from the target.
/// Orientation = Ry(yaw) * Rx(pitch) * Rz(roll), radians (pitch > 0 looks down, forward = +Z); this matches
/// the quaternion stored in CameraPath keys.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraKey {
    pub time: f32,
    /// CameraCustom only; CameraPath keys read as `Hermite`.
    pub interpolation: Interpolation,
    pub position: [f32; 3],
    pub pitch_yaw_roll: [f32; 3],
    /// Vertical field of view in degrees.
    pub fov: f32,
    pub anchor_rot: bool,
    pub anchor: i32,
    pub anchor_vis: bool,
    pub target: i32,
    pub target_position: [f32; 3],
    /// CameraCustom only.
    pub left_tangent: [f32; 3],
    pub right_tangent: [f32; 3],
    /// CameraPath only (1.0 for CameraCustom).
    pub weight: f32,
    /// CameraPath only: orientation quaternion `[x, y, z, w]` (redundant with `pitch_yaw_roll`).
    pub orientation: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FadeKey {
    pub time: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShakeKey {
    pub time: f32,
    pub intensity: f32,
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MusicKey {
    pub time: f32,
    pub music_volume: f32,
    pub sound_volume: f32,
}

/// Time block key: game time `value` at clip time `time`, `tangent` its slope (time speed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeKey {
    pub time: f32,
    pub value: f32,
    pub tangent: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorParams {
    pub inverse: f32,
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub rgb: [f32; 3],
    pub unknown: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FxColorsKey {
    pub time: f32,
    pub intensity: f32,
    pub blend_z: f32,
    pub distance: f32,
    pub far_distance: f32,
    pub near: ColorParams,
    pub far: ColorParams,
}

/// Placement key of `CControlEffectSimi` (0x07010005, 48 bytes); screen space, x right, y up, about -1..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectKey {
    pub time: f32,
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub opacity: f32,
    pub depth: f32,
    /// Zero in all GameData files.
    pub unknown: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect {
    pub keys: Vec<EffectKey>,
    pub centered: bool,
    pub color_blend_mode: u32,
    pub continuous: bool,
    pub interpolated: bool,
}

/// Inline `CSystemFidFile` reference: u8 version, [32-byte checksum], path, [locator url].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRef {
    pub version: u8,
    pub path: String,
    pub locator_url: String,
    /// SHA-256 of the file from version 3 on.
    pub checksum: Option<[u8; 32]>,
}

/// Orbital camera key (chunk 0x030A3001 / 0x030A0001): a camera on a sphere around a target.
/// Layout from GBX.NET 2.5.1; no TMF file in GameData contains this block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbitalKey {
    pub time: f32,
    /// Single byte of unknown meaning (`ArchiveMarker` in GBX.NET).
    pub marker: u8,
    pub radius: f32,
    pub longitude: f32,
    pub latitude: f32,
    pub target_position: [f32; 3],
    /// Vertical field of view in degrees.
    pub fov: f32,
    pub min_render_distance: f32,
    pub max_render_distance: f32,
    pub clip_ent_id: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BloomKey {
    pub time: f32,
    pub intensity: f32,
    pub sensitivity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlurDepthKey {
    pub time: f32,
    pub lens_size: f32,
    pub force_focus: bool,
    pub focus_z: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StereoKey {
    pub time: f32,
    pub up_to_max: f32,
    pub screen_distance: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SoundKey {
    pub time: f32,
    pub volume: f32,
    pub pan: f32,
}

/// One chunk of a sound block. A block carries any subset of these; the layouts are those GBX.NET 2.5.1 writes
/// (no TMF file in GameData contains a sound block, so they are unchecked against the game's own files).
#[derive(Clone, Debug, PartialEq)]
pub enum SoundChunk {
    /// 0x030A7000: start, end, one unknown word, keys.
    V0 { start: f32, end: f32, unknown: u32, keys: Vec<SoundKey> },
    /// 0x030A7001 (`extra` absent) and 0x030A7004 (`extra` = one word between the file reference and the keys):
    /// version word, 29 bytes before the file reference (all zero in GBX.NET output), path, locator URL, keys.
    File { chunk: u32, version: u32, lead: Vec<u8>, path: String, locator_url: String, extra: Option<u32>, keys: Vec<SoundKey> },
    /// 0x030A7002: play count, looping.
    Play { play_count: u32, looping: bool },
    /// 0x030A7003: one word, play count, looping, one flag.
    Play2 { unknown: u32, play_count: u32, looping: bool, flag: bool },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub chunks: Vec<SoundChunk>,
}

impl Sound {
    pub fn keys(&self) -> &[SoundKey] {
        self.chunks
            .iter()
            .rev()
            .find_map(|c| match c {
                SoundChunk::V0 { keys, .. } | SoundChunk::File { keys, .. } => Some(keys.as_slice()),
                _ => None,
            })
            .unwrap_or(&[])
    }

    /// Sound file path relative to the game/user folder.
    pub fn path(&self) -> &str {
        self.chunks
            .iter()
            .find_map(|c| match c {
                SoundChunk::File { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .unwrap_or("")
    }

    pub fn play_count(&self) -> u32 {
        self.chunks
            .iter()
            .find_map(|c| match c {
                SoundChunk::Play { play_count, .. } | SoundChunk::Play2 { play_count, .. } => Some(*play_count),
                _ => None,
            })
            .unwrap_or(1)
    }

    pub fn looping(&self) -> bool {
        self.chunks.iter().any(|c| matches!(c, SoundChunk::Play { looping: true, .. } | SoundChunk::Play2 { looping: true, .. }))
    }

    /// Time range: the key times, or the stored start/end of chunk 0x030A7000.
    pub fn range(&self) -> (f32, f32) {
        let keys = self.keys();
        match (keys.first(), keys.last()) {
            (Some(a), Some(b)) => (a.time, b.time),
            _ => self
                .chunks
                .iter()
                .find_map(|c| match c {
                    SoundChunk::V0 { start, end, .. } => Some((*start, *end)),
                    _ => None,
                })
                .unwrap_or((0.0, 0.0)),
        }
    }
}

/// Triangles2D/3D (chunk 0x03029001 of the base class); `positions` is key-major,
/// `times.len() * vertices_per_key` points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Triangles {
    pub times: Vec<f32>,
    pub vertices_per_key: usize,
    pub positions: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub triangles: Vec<[u32; 3]>,
    pub unknown: [u32; 7],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    CameraCustom { keys: Vec<CameraKey> },
    CameraPath { keys: Vec<CameraKey> },
    /// Game camera by name (`Internal`, `<Default>`, `Behind`, `Near`, `Top`, ...).
    CameraGame { start: f32, end: f32, camera: String, clip_ent_id: i32 },
    Fade { keys: Vec<FadeKey>, color: [f32; 3], unknown: f32 },
    Text { text: String, effect: Effect, color: [f32; 3] },
    Image { effect: Effect, image: FileRef },
    Triangles2D(Triangles),
    Triangles3D(Triangles),
    Trails { start: f32, end: f32 },
    FxBlurMotion { start: f32, end: f32 },
    Shake { keys: Vec<ShakeKey> },
    MusicEffect { keys: Vec<MusicKey> },
    FxColors { keys: Vec<FxColorsKey> },
    Time { keys: Vec<TimeKey> },
    /// `ghost_node`: node index of a `CGameCtnGhost`, stored in this block if `inline` (not decoded here;
    /// `ghost_raw` keeps its bytes from after the class id up to and including its end marker).
    Ghost { start: f32, end: f32, ghost_node: u32, inline: bool, offset: f32, ghost_raw: Vec<u8> },
    CameraOrbital { keys: Vec<OrbitalKey> },
    Sound(Sound),
    FxBloom { keys: Vec<BloomKey> },
    FxBlurDepth { keys: Vec<BlurDepthKey> },
    Stereo3d { keys: Vec<StereoKey> },
}

impl Block {
    /// Time range on the clip timeline in seconds.
    pub fn range(&self) -> (f32, f32) {
        fn span<T>(keys: &[T], t: impl Fn(&T) -> f32) -> (f32, f32) {
            match (keys.first(), keys.last()) {
                (Some(a), Some(b)) => (t(a), t(b)),
                _ => (0.0, 0.0),
            }
        }
        match self {
            Block::CameraCustom { keys } | Block::CameraPath { keys } => span(keys, |k| k.time),
            Block::CameraGame { start, end, .. }
            | Block::Trails { start, end }
            | Block::FxBlurMotion { start, end }
            | Block::Ghost { start, end, .. } => (*start, *end),
            Block::Fade { keys, .. } => span(keys, |k| k.time),
            Block::Text { effect, .. } | Block::Image { effect, .. } => span(&effect.keys, |k| k.time),
            Block::Triangles2D(t) | Block::Triangles3D(t) => span(&t.times, |t| *t),
            Block::Shake { keys } => span(keys, |k| k.time),
            Block::MusicEffect { keys } => span(keys, |k| k.time),
            Block::FxColors { keys } => span(keys, |k| k.time),
            Block::Time { keys } => span(keys, |k| k.time),
            Block::CameraOrbital { keys } => span(keys, |k| k.time),
            Block::Sound(s) => s.range(),
            Block::FxBloom { keys } => span(keys, |k| k.time),
            Block::FxBlurDepth { keys } => span(keys, |k| k.time),
            Block::Stereo3d { keys } => span(keys, |k| k.time),
        }
    }

    /// Class id of the block's node.
    pub fn class_id(&self) -> u32 {
        match self {
            Block::CameraCustom { .. } => 0x030A_2000,
            Block::CameraPath { .. } => 0x030A_1000,
            Block::CameraGame { .. } => 0x0308_4000,
            Block::Fade { .. } => 0x030A_B000,
            Block::Text { .. } => 0x030A_8000,
            Block::Image { .. } => 0x030A_5000,
            Block::Triangles2D(_) => 0x0304_B000,
            Block::Triangles3D(_) => 0x0304_C000,
            Block::Trails { .. } => 0x030A_9000,
            Block::FxBlurMotion { .. } => 0x0308_2000,
            Block::Shake { .. } => 0x030A_4000,
            Block::MusicEffect { .. } => 0x030A_6000,
            Block::FxColors { .. } => 0x0308_0000,
            Block::Time { .. } => 0x0308_5000,
            Block::Ghost { .. } => 0x030E_5000,
            Block::CameraOrbital { .. } => 0x030A_3000,
            Block::Sound(_) => 0x030A_7000,
            Block::FxBloom { .. } => 0x0308_3000,
            Block::FxBlurDepth { .. } => 0x0308_1000,
            Block::Stereo3d { .. } => 0x0302_4000,
        }
    }

    /// Short English name for lists and the editor.
    pub fn kind(&self) -> &'static str {
        match self {
            Block::CameraCustom { .. } => "Camera (custom)",
            Block::CameraPath { .. } => "Camera (path)",
            Block::CameraGame { .. } => "Camera (game)",
            Block::Fade { .. } => "Fade",
            Block::Text { .. } => "Text",
            Block::Image { .. } => "Image",
            Block::Triangles2D(_) => "Triangles 2D",
            Block::Triangles3D(_) => "Triangles 3D",
            Block::Trails { .. } => "Trails",
            Block::FxBlurMotion { .. } => "Motion blur",
            Block::Shake { .. } => "Shake",
            Block::MusicEffect { .. } => "Music effect",
            Block::FxColors { .. } => "Colors",
            Block::Time { .. } => "Time",
            Block::Ghost { .. } => "Ghost",
            Block::CameraOrbital { .. } => "Camera (orbital)",
            Block::Sound(_) => "Sound",
            Block::FxBloom { .. } => "Bloom",
            Block::FxBlurDepth { .. } => "Depth of field",
            Block::Stereo3d { .. } => "Stereo 3D",
        }
    }
}

impl Clip {
    /// End of the last block in seconds.
    pub fn duration(&self) -> f32 {
        self.tracks.iter().flat_map(|t| &t.blocks).map(|b| b.range().1).fold(0.0, f32::max)
    }
}

/// Decodes the clips of a challenge, a replay (its embedded challenge) or a `.Clip.Gbx`.
pub fn media_clips(bytes: &[u8]) -> Result<MediaClips, Error> {
    let gbx = Gbx::parse(bytes)?;
    if normalize(gbx.header.class_id) == CLIP {
        let clip = read_clip_body(&mut Reader::new(&gbx.body, 0), CLIP)?;
        return Ok(MediaClips { root: Some(clip), ..Default::default() });
    }
    // A replay's embedded challenge comes first: the outer body also holds its packed bytes, whose
    // literal runs can contain the chunk id.
    let mut m = None;
    for at in embedded_gbx_offsets(&gbx.body) {
        if let Ok(inner) = Gbx::parse(&gbx.body[at..]) {
            m = challenge_clips(&inner.body)?;
            if m.is_some() {
                break;
            }
        }
    }
    let mut m = match m {
        Some(m) => m,
        None => challenge_clips(&gbx.body)?.unwrap_or_default(),
    };
    m.replay = replay_clip(&gbx.body);
    Ok(m)
}

/// Clip of replay chunk 0x03093015 (node reference right after the chunk id).
fn replay_clip(body: &[u8]) -> Option<Clip> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    (0..body.len().saturating_sub(12))
        .filter(|&at| word(at).map(normalize) == Some(0x0309_3015) && word(at + 8).map(normalize) == Some(CLIP))
        .find_map(|at| decode_clip_at(body, at + 4).ok())
}

/// Finds chunk 0x03043021 (intro, in-game group, end-race group) or 0x03043049 (u32 version, intro, podium,
/// in-game, end-race) by its id followed by a clip node header or -1, and decodes it.
fn challenge_clips(body: &[u8]) -> Result<Option<MediaClips>, Error> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let clip_or_none = |at: usize| match word(at) {
        Some(u32::MAX) => true,
        Some(i) if i > 0 && i < 0x10_0000 => word(at + 4).map(normalize) == Some(CLIP),
        _ => false,
    };
    // A false signature hit fails to decode; the next candidate is tried.
    let mut error = None;
    for at in 0..body.len().saturating_sub(12) {
        let (v49, first) = match word(at).map(normalize) {
            Some(0x0304_3021) => (false, at + 4),
            Some(0x0304_3049) if word(at + 4).is_some_and(|v| v < 16) => (true, at + 8),
            _ => continue,
        };
        if !clip_or_none(first) {
            continue;
        }
        let decode = || -> Result<MediaClips, Error> {
            let mut r = Reader::new(body, first);
            let mut m = MediaClips { intro: r.node(&[CLIP], read_clip_body)?, ..Default::default() };
            if v49 {
                m.podium = r.node(&[CLIP], read_clip_body)?;
            }
            m.in_game = r.node(&[CLIP_GROUP], read_group_body)?;
            m.end_race = r.node(&[CLIP_GROUP], read_group_body)?;
            Ok(m)
        };
        match decode() {
            Ok(m) => return Ok(Some(m)),
            Err(e) => error = Some(e),
        }
    }
    error.map_or(Ok(None), Err)
}

/// Decodes the block node whose header (`u32 index`, `u32 class`) starts at `offset`, as listed by
/// [`MediaBlock::offset`].
pub fn decode_block_at(body: &[u8], offset: usize) -> Result<Block, Error> {
    let mut r = Reader::new(body, offset);
    r.u32()?;
    let class = normalize(r.u32()?);
    read_block_body(&mut r, class)
}

/// Decodes the clip node whose header starts at `offset` ([`MediaClip::offset`]).
pub fn decode_clip_at(body: &[u8], offset: usize) -> Result<Clip, Error> {
    let mut r = Reader::new(body, offset);
    r.node(&[CLIP], read_clip_body)?.ok_or_else(|| fmt("empty clip reference"))
}

/// Decodes the clip group node whose header starts at `offset`.
pub fn decode_group_at(body: &[u8], offset: usize) -> Result<ClipGroup, Error> {
    let mut r = Reader::new(body, offset);
    r.node(&[CLIP_GROUP], read_group_body)?.ok_or_else(|| fmt("empty clip group reference"))
}

fn fmt(msg: impl Into<String>) -> Error {
    Error::Format(msg.into())
}

const EFFECT_SIMI: u32 = 0x0701_0000;
const GHOST: u32 = 0x0309_2000;

enum NodeRef<T> {
    None,
    Ref(u32),
    Inline(u32, T),
}

/// Sequential reader over a body with node-index bookkeeping and best-effort lookback strings.
struct Reader<'a> {
    c: crate::Cursor<'a>,
    seen: std::collections::HashSet<u32>,
    /// New lookback strings of the whole body in file order, found by signature on first use.
    strings: Option<Vec<(usize, String)>>,
}

impl<'a> Reader<'a> {
    fn new(body: &'a [u8], pos: usize) -> Self {
        Self { c: crate::Cursor::new(body, pos), seen: Default::default(), strings: None }
    }
    fn u32(&mut self) -> Result<u32, Error> {
        self.c.u32()
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.c.u32()? as i32)
    }
    fn f32(&mut self) -> Result<f32, Error> {
        self.c.f32()
    }
    fn bool(&mut self) -> Result<bool, Error> {
        match self.c.u32()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(fmt(format!("bool {v:#x} at {}", self.c.pos - 4))),
        }
    }
    fn floats<const N: usize>(&mut self) -> Result<[f32; N], Error> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f32()?;
        }
        Ok(out)
    }
    fn expect(&mut self, v: u32) -> Result<(), Error> {
        let at = self.c.pos;
        match self.u32()? {
            w if w == v => Ok(()),
            w => Err(fmt(format!("expected {v:#x}, found {w:#x} at {at}"))),
        }
    }
    fn string(&mut self) -> Result<String, Error> {
        let n = self.u32()? as usize;
        if n > 0x10000 {
            return Err(fmt(format!("string length {n} at {}", self.c.pos - 4)));
        }
        Ok(String::from_utf8_lossy(self.c.take(n)?).into_owned())
    }
    fn count(&mut self, min_item: usize) -> Result<usize, Error> {
        let n = self.u32()? as usize;
        if n > 0x10_0000 || n * min_item > self.c.remaining() {
            return Err(fmt(format!("list length {n} at {}", self.c.pos - 4)));
        }
        Ok(n)
    }
    fn list<T>(&mut self, min_item: usize, mut f: impl FnMut(&mut Self) -> Result<T, Error>) -> Result<Vec<T>, Error> {
        let n = self.count(min_item)?;
        (0..n).map(|_| f(self)).collect()
    }
    /// Lookback id. The version word (2/3) precedes only the first id of a body, so it may be absent.
    fn id(&mut self) -> Result<String, Error> {
        let mut w = self.u32()?;
        if w == 2 || w == 3 {
            w = self.u32()?;
        }
        if w == u32::MAX {
            return Ok(String::new());
        }
        if w & 0xC000_0000 == 0 {
            return Ok(format!("#{w}"));
        }
        if w & 0x3FFF_FFFF == 0 {
            return self.string();
        }
        let n = (w & 0x3FFF_FFFF) as usize;
        let pos = self.c.pos;
        let bytes = self.c.bytes;
        let strings = self.strings.get_or_insert_with(|| lookback_strings(bytes));
        let found = strings.iter().filter(|(at, _)| *at < pos).nth(n - 1);
        Ok(found.map_or_else(|| format!("#lookback{n}"), |(_, s)| s.clone()))
    }
    fn node<T>(&mut self, classes: &[u32], f: impl FnOnce(&mut Self, u32) -> Result<T, Error>) -> Result<Option<T>, Error> {
        Ok(match self.node_or_ref(classes, f)? {
            NodeRef::Inline(_, v) => Some(v),
            _ => None,
        })
    }
    /// Node reference: -1, a back reference, or an inline node of one of `classes` (any known block if empty).
    /// Nodes read before the decoded range look new; they count as references unless a wanted class id follows.
    fn node_or_ref<T>(
        &mut self,
        classes: &[u32],
        f: impl FnOnce(&mut Self, u32) -> Result<T, Error>,
    ) -> Result<NodeRef<T>, Error> {
        let index = self.u32()?;
        if index == u32::MAX {
            return Ok(NodeRef::None);
        }
        let class = self.c.peek_u32().map(normalize).unwrap_or(0);
        let wanted = if classes.is_empty() { is_known_block(class) } else { classes.contains(&class) };
        if self.seen.contains(&index) || !wanted {
            return Ok(NodeRef::Ref(index));
        }
        self.u32()?;
        self.seen.insert(index);
        Ok(NodeRef::Inline(index, f(self, class)?))
    }
    /// Calls `f` per chunk until `FACADE01`; `f` returns false for chunks it does not know, which is an error
    /// unless the chunk is skippable.
    fn chunks(&mut self, class: u32, mut f: impl FnMut(&mut Self, u32) -> Result<bool, Error>) -> Result<(), Error> {
        loop {
            let at = self.c.pos;
            let id = normalize(self.u32()?);
            if id == crate::gbx::FACADE {
                return Ok(());
            }
            if self.c.peek_u32().is_ok_and(|w| w == crate::gbx::SKIP) {
                self.u32()?;
                let end = self.c.pos + self.u32()? as usize;
                if !f(self, id)? {
                    self.c.pos = end;
                } else if self.c.pos != end {
                    return Err(fmt(format!("chunk {id:08X} size mismatch at {at}")));
                }
            } else if !f(self, id)? {
                return Err(fmt(format!("unknown chunk {id:08X} of class {class:08X} at {at}")));
            }
        }
    }
}

/// New lookback strings (`0x40000000`/`0x80000000`, length, text) of a body in file order. A signature scan,
/// not a parse: back references resolve correctly as long as no string is missed or invented before them.
fn lookback_strings(body: &[u8]) -> Vec<(usize, String)> {
    let word = |at: usize| u32::from_le_bytes(body[at..at + 4].try_into().unwrap());
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= body.len() {
        let w = word(at);
        if w == 0x4000_0000 || w == 0x8000_0000 {
            let n = word(at + 4) as usize;
            let text = body.get(at + 8..at + 8 + n).and_then(|b| std::str::from_utf8(b).ok());
            if let Some(s) = text.filter(|s| (1..=64).contains(&n) && s.chars().all(|c| !c.is_control())) {
                out.push((at, s.to_owned()));
                at += 8 + n;
                continue;
            }
        }
        at += 1;
    }
    out
}

/// The older chunks here and below: `Chunk` of the clip analysis of the original executable, game camera
/// analysis of the original executable and custom analysis of the original executable in the exe.
fn read_group_body(r: &mut Reader<'_>, _class: u32) -> Result<ClipGroup, Error> {
    let mut g = ClipGroup::default();
    r.chunks(CLIP_GROUP, |r, id| {
        if !matches!(id, 0x0307_A002 | 0x0307_A003) {
            return Ok(false);
        }
        r.expect(10)?;
        g.clips = r.list(4, |r| Ok(r.node(&[CLIP], read_clip_body)?.unwrap_or_default()))?;
        g.triggers = r.list(20, |r| {
            if id == 0x0307_A002 {
                let coords = r.list(12, |r| Ok([r.i32()?, r.i32()?, r.i32()?]))?;
                let unknown = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
                return Ok(ClipTrigger { coords, unknown, ..Default::default() });
            }
            let unknown = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
            let condition = r.u32()?;
            let condition_value = r.f32()?;
            let coords = r.list(12, |r| Ok([r.i32()?, r.i32()?, r.i32()?]))?;
            Ok(ClipTrigger { coords, condition, condition_value, unknown })
        })?;
        Ok(true)
    })?;
    Ok(g)
}

fn read_clip_body(r: &mut Reader<'_>, _class: u32) -> Result<Clip, Error> {
    let mut clip = Clip { local_player_clip_ent_index: -1, ..Default::default() };
    r.chunks(CLIP, |r, id| {
        match id {
            0x0307_9004 => {
                r.u32()?;
            }
            0x0307_9003 | 0x0307_9005 => {
                r.expect(10)?;
                clip.tracks = r.list(4, |r| Ok(r.node(&[TRACK], read_track_body)?.unwrap_or_default()))?;
                clip.name = r.string()?;
            }
            0x0307_9007 => clip.local_player_clip_ent_index = r.i32()?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(clip)
}

fn read_track_body(r: &mut Reader<'_>, _class: u32) -> Result<Track, Error> {
    let mut t = Track::default();
    r.chunks(TRACK, |r, id| {
        match id {
            0x0307_8001 => {
                t.name = r.string()?;
                r.expect(10)?;
                t.blocks = r.list(4, |r| r.node(&[], read_block_body))?.into_iter().flatten().collect();
                // Unused word; uninitialised memory (0xCCCCCCCC) in GameData.
                t.extra[0] = r.u32()?;
            }
            0x0307_8002 => {
                // A track with a music effect block plays on, whatever the file says.
                t.keep_playing = r.bool()? || t.blocks.iter().any(|b| matches!(b, Block::MusicEffect { .. }));
            }
            0x0307_8003 => t.extra[1] = r.u32()?,
            0x0307_8004 => {
                t.keep_playing = r.bool()?;
                t.extra[1] = r.u32()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(t)
}

fn read_effect(r: &mut Reader<'_>) -> Result<Effect, Error> {
    let body = |r: &mut Reader<'_>, _| {
        let mut e = Effect::default();
        r.chunks(EFFECT_SIMI, |r, id| {
            if id != 0x0701_0005 {
                return Ok(false);
            }
            e.keys = r.list(48, |r| {
                let [time, x, y, rotation, sx, sy, opacity, depth] = r.floats::<8>()?;
                Ok(EffectKey { time, position: [x, y], rotation, scale: [sx, sy], opacity, depth, unknown: r.floats()? })
            })?;
            e.centered = r.bool()?;
            e.color_blend_mode = r.u32()?;
            e.continuous = r.bool()?;
            e.interpolated = r.bool()?;
            Ok(true)
        })?;
        Ok(e)
    };
    Ok(r.node(&[EFFECT_SIMI], body)?.unwrap_or_default())
}

fn read_file_ref(r: &mut Reader<'_>) -> Result<FileRef, Error> {
    let version = r.c.u8()?;
    let checksum = if version >= 3 { Some(r.c.take(32)?.try_into().expect("32 bytes")) } else { None };
    let path = r.string()?;
    let locator_url = if (!path.is_empty() && version >= 1) || version >= 3 { r.string()? } else { String::new() };
    Ok(FileRef { version, path, locator_url, checksum })
}

fn read_camera_key(r: &mut Reader<'_>, path: bool) -> Result<CameraKey, Error> {
    let mut k = CameraKey { time: r.f32()?, weight: 1.0, ..Default::default() };
    if !path {
        k.interpolation = Interpolation::from_u32(r.u32()?);
        // Two words, zero in all GameData keys.
        r.u32()?;
        r.u32()?;
    }
    k.position = r.floats()?;
    k.pitch_yaw_roll = r.floats()?;
    k.fov = r.f32()?;
    k.anchor_rot = r.bool()?;
    k.anchor = r.i32()?;
    k.anchor_vis = r.bool()?;
    k.target = r.i32()?;
    k.target_position = r.floats()?;
    if path {
        k.weight = r.f32()?;
        k.orientation = r.floats()?;
    } else {
        k.left_tangent = r.floats()?;
        k.right_tangent = r.floats()?;
    }
    Ok(k)
}

fn read_triangles(r: &mut Reader<'_>) -> Result<Triangles, Error> {
    let times = r.list(4, |r| r.f32())?;
    let keys = r.count(0)?;
    let vertices_per_key = r.count(0)?;
    if keys != times.len() || keys * vertices_per_key * 12 > r.c.remaining() {
        return Err(fmt("triangle key count"));
    }
    let positions = (0..keys * vertices_per_key).map(|_| r.floats::<3>()).collect::<Result<_, _>>()?;
    let colors = r.list(16, |r| r.floats::<4>())?;
    let triangles = r.list(12, |r| Ok([r.u32()?, r.u32()?, r.u32()?]))?;
    let mut unknown = [0; 7];
    for u in &mut unknown {
        *u = r.u32()?;
    }
    Ok(Triangles { times, vertices_per_key, positions, colors, triangles, unknown })
}

/// Skips an inline `CGameCtnGhost` without decoding it: it ends at the first `FACADE01, f32, FACADE01`
/// (ghost end, the block's `offset`, block end). Returns the skipped bytes.
fn skip_inline_ghost(r: &mut Reader<'_>) -> Result<Vec<u8>, Error> {
    let body = r.c.bytes;
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let start = r.c.pos;
    let mut at = start;
    while let Some(w) = word(at) {
        if w == crate::gbx::FACADE && word(at + 8) == Some(crate::gbx::FACADE) {
            r.c.pos = at + 4;
            return Ok(body[start..at + 4].to_vec());
        }
        at += 1;
    }
    Err(Error::Truncated(r.c.pos))
}

/// Older blocks hold the camera's place in the car's list instead of its name; the exe puts the name in once the car is
/// there and takes the first camera for a place the list does not have. The lists of StadiumCar and CoastCar.
fn numbered_camera(place: i32) -> &'static str {
    match place {
        -1 => "<Default>",
        1 => "Close",
        2 => "Internal",
        _ => "Behind",
    }
}

fn read_block_body(r: &mut Reader<'_>, class: u32) -> Result<Block, Error> {
    let mut block = None;
    let mut text_color = [1.0; 3];
    let mut sound = Sound::default();
    r.chunks(class, |r, id| {
        let b = match (class, id) {
            (0x030A_2000, 0x030A_2002 | 0x030A_2005) => Block::CameraCustom { keys: r.list(96, |r| read_camera_key(r, false))? },
            (0x030A_1000, 0x030A_1002) => Block::CameraPath { keys: r.list(80, |r| read_camera_key(r, true))? },
            (0x0308_4000, 0x0308_4003) => {
                Block::CameraGame { start: r.f32()?, end: r.f32()?, camera: r.id()?, clip_ent_id: r.i32()? }
            }
            (0x0308_4000, 0x0308_4001) => {
                let (start, end) = (r.f32()?, r.f32()?);
                Block::CameraGame { start, end, camera: numbered_camera(r.i32()?).into(), clip_ent_id: r.i32()? }
            }
            (0x030A_B000, 0x030A_B000) => Block::Fade {
                keys: r.list(8, |r| Ok(FadeKey { time: r.f32()?, opacity: r.f32()? }))?,
                color: r.floats()?,
                unknown: r.f32()?,
            },
            (0x030A_8000, 0x030A_8001) => Block::Text { text: r.string()?, effect: read_effect(r)?, color: [1.0; 3] },
            (0x030A_8000, 0x030A_8002) => {
                text_color = r.floats()?;
                return Ok(true);
            }
            (0x030A_5000, 0x030A_5000) => Block::Image { effect: read_effect(r)?, image: read_file_ref(r)? },
            (0x0304_B000, 0x0302_9001) => Block::Triangles2D(read_triangles(r)?),
            (0x0304_C000, 0x0302_9001) => Block::Triangles3D(read_triangles(r)?),
            (0x030A_9000, 0x030A_9000) => Block::Trails { start: r.f32()?, end: r.f32()? },
            (0x0308_2000, 0x0308_2000) => Block::FxBlurMotion { start: r.f32()?, end: r.f32()? },
            (0x030A_4000, 0x030A_4000) => Block::Shake {
                keys: r.list(12, |r| Ok(ShakeKey { time: r.f32()?, intensity: r.f32()?, speed: r.f32()? }))?,
            },
            (0x030A_6000, 0x030A_6001) => Block::MusicEffect {
                keys: r.list(12, |r| Ok(MusicKey { time: r.f32()?, music_volume: r.f32()?, sound_volume: r.f32()? }))?,
            },
            (0x0308_5000, 0x0308_5000) => Block::Time {
                keys: r.list(12, |r| Ok(TimeKey { time: r.f32()?, value: r.f32()?, tangent: r.f32()? }))?,
            },
            (0x0308_0000, 0x0308_0003) => Block::FxColors {
                keys: r.list(116, |r| {
                    let [time, intensity, blend_z, distance, far_distance] = r.floats::<5>()?;
                    let mut params = || -> Result<ColorParams, Error> {
                        let [inverse, hue, saturation, brightness, contrast] = r.floats::<5>()?;
                        Ok(ColorParams { inverse, hue, saturation, brightness, contrast, rgb: r.floats()?, unknown: r.floats()? })
                    };
                    let near = params()?;
                    let far = params()?;
                    Ok(FxColorsKey { time, intensity, blend_z, distance, far_distance, near, far })
                })?,
            },
            (0x030A_3000 | 0x030A_0000, 0x030A_3001 | 0x030A_0001) => {
                r.u32()?;
                Block::CameraOrbital {
                    keys: r.list(45, |r| {
                        let time = r.f32()?;
                        let marker = r.c.u8()?;
                        let [radius, longitude, latitude] = r.floats::<3>()?;
                        let target_position = r.floats()?;
                        let [fov, min_render_distance, max_render_distance] = r.floats::<3>()?;
                        let clip_ent_id = r.i32()?;
                        Ok(OrbitalKey { time, marker, radius, longitude, latitude, target_position, fov, min_render_distance, max_render_distance, clip_ent_id })
                    })?,
                }
            }
            (0x0308_3000, 0x0308_3001) => Block::FxBloom {
                keys: r.list(12, |r| Ok(BloomKey { time: r.f32()?, intensity: r.f32()?, sensitivity: r.f32()? }))?,
            },
            (0x0308_1000, 0x0308_1001) => Block::FxBlurDepth {
                keys: r.list(16, |r| {
                    Ok(BlurDepthKey { time: r.f32()?, lens_size: r.f32()?, force_focus: r.bool()?, focus_z: r.f32()? })
                })?,
            },
            (0x0302_4000, 0x0302_4000) => Block::Stereo3d {
                keys: r.list(12, |r| Ok(StereoKey { time: r.f32()?, up_to_max: r.f32()?, screen_distance: r.f32()? }))?,
            },
            (0x030A_7000, 0x030A_7000..=0x030A_7004) => {
                let keys = |r: &mut Reader<'_>| r.list(12, |r| Ok(SoundKey { time: r.f32()?, volume: r.f32()?, pan: r.f32()? }));
                let chunk = match id {
                    0x030A_7000 => SoundChunk::V0 { start: r.f32()?, end: r.f32()?, unknown: r.u32()?, keys: keys(r)? },
                    0x030A_7001 | 0x030A_7004 => {
                        let version = r.u32()?;
                        let lead = r.c.take(29)?.to_vec();
                        let (path, locator_url) = (r.string()?, r.string()?);
                        let extra = (id == 0x030A_7004).then(|| r.u32()).transpose()?;
                        SoundChunk::File { chunk: id, version, lead, path, locator_url, extra, keys: keys(r)? }
                    }
                    0x030A_7002 => SoundChunk::Play { play_count: r.u32()?, looping: r.bool()? },
                    _ => SoundChunk::Play2 { unknown: r.u32()?, play_count: r.u32()?, looping: r.bool()?, flag: r.bool()? },
                };
                sound.chunks.push(chunk);
                return Ok(true);
            }
            (0x030E_5000, 0x030E_5001) => {
                let (start, end) = (r.f32()?, r.f32()?);
                let (ghost_node, inline, ghost_raw) = match r.node_or_ref(&[GHOST], |r, _| skip_inline_ghost(r))? {
                    NodeRef::Inline(i, raw) => (i, true, raw),
                    NodeRef::Ref(i) => (i, false, Vec::new()),
                    NodeRef::None => (u32::MAX, false, Vec::new()),
                };
                Block::Ghost { start, end, ghost_node, inline, offset: r.f32()?, ghost_raw }
            }
            _ => return Ok(false),
        };
        block = Some(b);
        Ok(true)
    })?;
    match block {
        Some(Block::Text { text, effect, .. }) => Ok(Block::Text { text, effect, color: text_color }),
        Some(b) => Ok(b),
        None if !sound.chunks.is_empty() => Ok(Block::Sound(sound)),
        None => Err(fmt(format!("no content chunk in block {class:08X}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    #[test]
    fn nests_clip_track_blocks() {
        let mut b = vec![1u8, 2, 3];
        for x in [0x0304_3021, 2, CLIP, CLIP | 0x0D, 0, 10, 1, 3, TRACK, TRACK | 1, 0, 1, 4, 0x030A_2000, 0x030A_2006] {
            w(&mut b, x);
        }
        for x in [0, crate::gbx::FACADE, 5, 0x030A_8000, 0x030A_8001, 0, crate::gbx::FACADE, 6, 0x0312_3000, 0x0312_3002, 7] {
            w(&mut b, x);
        }
        w(&mut b, crate::gbx::FACADE);
        let inv = scan_body(&b, 10, 0x0304_3000);
        assert_eq!(inv.clips.len(), 1);
        assert_eq!(inv.clips[0].chunk_ids, vec![CLIP | 0x0D]);
        let t = &inv.clips[0].tracks[0];
        assert_eq!(t.chunk_ids, vec![TRACK | 1]);
        let classes: Vec<_> = t.blocks.iter().map(|b| (b.class_id, b.known)).collect();
        assert_eq!(classes, vec![(0x030A_2000, true), (0x030A_8000, true), (0x0312_3000, false)]);
        assert_eq!(t.blocks[2].chunk_ids, vec![0x0312_3002]);
        assert_eq!(inv.orphans, 0);
    }

    #[test]
    fn unknown_class_outside_a_track_is_ignored_and_garbage_never_panics() {
        let mut b = Vec::new();
        for x in [3, 0x0312_3000, 0x0312_3002] {
            w(&mut b, x);
        }
        assert_eq!(scan_body(&b, 10, 0), MediaInventory::default());
        let noise: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for n in 0..64 {
            let _ = scan_body(&noise[n..], 100, CLIP);
        }
        assert!(media_inventory(&noise).is_err());
    }

    #[test]
    fn decodes_clip_with_fade_and_text() {
        let f = |v: &mut Vec<u8>, x: f32| w(v, x.to_bits());
        let mut b = Vec::new();
        for x in [5, CLIP, CLIP | 4, u32::MAX, CLIP | 5, 10, 1, 6, TRACK, TRACK | 1, 1] {
            w(&mut b, x);
        }
        b.push(b'T');
        for x in [10, 2, 7, 0x030A_B000, 0x030A_B000, 2] {
            w(&mut b, x);
        }
        for x in [0.0, 1.0, 2.0, 0.0, 0.1, 0.2, 0.3, 1.0] {
            f(&mut b, x);
        }
        for x in [crate::gbx::FACADE, 8, 0x030A_8000, 0x030A_8001, 2, u32::from_le_bytes(*b"$oHi")] {
            w(&mut b, x);
        }
        b.truncate(b.len() - 2);
        for x in [9, 0x0701_0000, 0x0701_0005, 1] {
            w(&mut b, x);
        }
        for x in [0.5, -0.5, 0.25, 0.0, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0] {
            f(&mut b, x);
        }
        for x in [1, 0, 0, 1, crate::gbx::FACADE, 0x030A_8002] {
            w(&mut b, x);
        }
        for x in [1.0, 0.5, 0.0] {
            f(&mut b, x);
        }
        for x in [crate::gbx::FACADE, 0xCCCC_CCCC, TRACK | 4, 1, 0, crate::gbx::FACADE, 4] {
            w(&mut b, x);
        }
        b.extend_from_slice(b"Clip");
        for x in [CLIP | 7, u32::MAX, crate::gbx::FACADE] {
            w(&mut b, x);
        }
        let clip = decode_clip_at(&b, 0).unwrap();
        assert_eq!(clip.name, "Clip");
        let t = &clip.tracks[0];
        assert_eq!((t.name.as_str(), t.keep_playing, t.blocks.len()), ("T", true, 2));
        assert_eq!(
            t.blocks[0],
            Block::Fade {
                keys: vec![FadeKey { time: 0.0, opacity: 1.0 }, FadeKey { time: 2.0, opacity: 0.0 }],
                color: [0.1, 0.2, 0.3],
                unknown: 1.0
            }
        );
        let Block::Text { text, effect, color } = &t.blocks[1] else { panic!("{:?}", t.blocks[1]) };
        assert_eq!((text.as_str(), *color, effect.keys[0].position), ("$o", [1.0, 0.5, 0.0], [-0.5, 0.25]));
        assert!(effect.centered && effect.interpolated && !effect.continuous);
        assert_eq!(clip.duration(), 2.0);
        assert!(decode_clip_at(&b[..b.len() - 6], 0).is_err());
    }

    #[test]
    fn decodes_a_clip_group_of_an_old_track() {
        let mut b = Vec::new();
        // As in IslandC1: no intro, a group of one clip with one camera track, no clip at the end.
        for x in [0x2400_3021, u32::MAX, 3, 0x2407_7000, 0x2407_7002, 10, 1, 4, 0x2407_6000, 0x2407_6003, 10, 1, 5, 0x2406_1000, 0x2406_1001, 1] {
            w(&mut b, x);
        }
        b.push(b'T');
        for x in [10, 1, 6, 0x2406_D000, 0x2406_D001, 0, 3f32.to_bits(), 2, 7, crate::gbx::FACADE, 0x2406_9000] {
            w(&mut b, x);
        }
        for x in [0x2406_1002, 1, 0x2406_1003, 2, crate::gbx::FACADE, 4] {
            w(&mut b, x);
        }
        b.extend_from_slice(b"Clip");
        for x in [0x2407_6004, u32::MAX, crate::gbx::FACADE] {
            w(&mut b, x);
        }
        for x in [1, 2, 10, 5, 11, 10, 5, 12, 9, 9, 9, 0, crate::gbx::FACADE, u32::MAX] {
            w(&mut b, x);
        }
        let m = challenge_clips(&b).unwrap().unwrap();
        assert!(m.intro.is_none() && m.end_race.is_none());
        let g = m.in_game.unwrap();
        assert_eq!(g.triggers, [ClipTrigger { coords: vec![[10, 5, 11], [10, 5, 12]], unknown: [9, 9, 9, 0], ..Default::default() }]);
        let t = &g.clips[0].tracks[0];
        assert_eq!((g.clips[0].name.as_str(), t.name.as_str(), t.keep_playing, t.extra[1]), ("Clip", "T", true, 2));
        assert_eq!(t.blocks, [Block::CameraGame { start: 0.0, end: 3.0, camera: "Internal".into(), clip_ent_id: 7 }]);
        assert_eq!([-1, 0, 1, 2, 3].map(numbered_camera), ["<Default>", "Behind", "Close", "Internal", "Behind"]);
    }

    #[test]
    fn clip_file_root_has_no_inline_header() {
        let mut b = Vec::new();
        for x in [CLIP | 0x0D, 0, 10, 1, 1, TRACK, TRACK | 1, crate::gbx::FACADE] {
            w(&mut b, x);
        }
        let inv = scan_body(&b, 4, CLIP);
        assert_eq!(inv.clips.len(), 1);
        assert_eq!(inv.clips[0].tracks.len(), 1);
    }
}

#[cfg(test)]
mod real_data {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    #[derive(Default)]
    struct Tally {
        files: usize,
        failed: usize,
        with_clips: usize,
        groups: usize,
        clips: usize,
        tracks: usize,
        blocks: usize,
        orphans: usize,
        classes: BTreeMap<u32, (usize, Vec<u32>)>,
    }

    impl Tally {
        fn add(&mut self, bytes: &[u8]) {
            self.files += 1;
            let Ok(inv) = media_inventory(bytes) else {
                self.failed += 1;
                return;
            };
            self.with_clips += usize::from(!inv.clips.is_empty());
            self.groups += inv.clip_groups;
            self.clips += inv.clips.len();
            self.tracks += inv.tracks().count();
            self.orphans += inv.orphans;
            let containers = inv.clips.iter().map(|c| (CLIP, &c.chunk_ids)).chain(inv.tracks().map(|t| (TRACK, &t.chunk_ids)));
            for (class, ids) in containers {
                let e = self.classes.entry(class).or_default();
                e.0 += 1;
                for id in ids {
                    if !e.1.contains(id) {
                        e.1.push(*id);
                    }
                }
            }
            for b in inv.blocks() {
                self.blocks += 1;
                let e = self.classes.entry(b.class_id).or_default();
                e.0 += 1;
                for id in &b.chunk_ids {
                    if !e.1.contains(id) {
                        e.1.push(*id);
                    }
                }
            }
        }

        fn print(&self, label: &str) {
            println!(
                "{label}: {} files ({} unreadable), {} with clips; groups {}, clips {}, tracks {}, blocks {}, orphans {}",
                self.files, self.failed, self.with_clips, self.groups, self.clips, self.tracks, self.blocks, self.orphans
            );
            for (class, (n, ids)) in &self.classes {
                let mut ids = ids.clone();
                ids.sort_unstable();
                let ids: Vec<String> = ids.iter().map(|i| format!("{:03X}", i & 0xFFF)).collect();
                println!("  {class:08X} {:<38} {n:>6}  chunks {}", class_name(*class).unwrap_or("UNKNOWN"), ids.join(" "));
            }
        }
    }

    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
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

    #[test]
    #[ignore = "needs the TMUF packs and the user's TrackMania folder"]
    fn inventory_of_packs_and_user_files() {
        if let Some(packs) = tmf_paths::find_packs(None) {
            let set = tmf_pak::PackSet::open(&packs).expect("packs");
            let mut t = Tally::default();
            for e in set.list() {
                let lower = e.path.to_ascii_lowercase();
                let by_name = [".challenge.gbx", ".replay.gbx", ".clip.gbx"].iter().any(|x| lower.ends_with(x));
                if by_name || matches!(normalize(e.class_id), 0x0304_3000 | 0x0309_3000 | CLIP) {
                    match set.read_ref(e.file_ref) {
                        Ok(bytes) => t.add(&bytes),
                        Err(_) => {
                            t.files += 1;
                            t.failed += 1;
                        }
                    }
                }
            }
            t.print("packs");
            let mut g = Tally::default();
            let mut files = Vec::new();
            walk(&tmf_paths::game_dir_of(&packs).join("GameData"), &mut files);
            for f in files {
                if let Ok(bytes) = std::fs::read(&f) {
                    g.add(&bytes);
                }
            }
            g.print("GameData");
            assert!(g.files > 0);
        }
        let mut t = Tally::default();
        for dir in tmf_paths::user_dirs() {
            let mut files = Vec::new();
            walk(&dir, &mut files);
            for f in files {
                if let Ok(bytes) = std::fs::read(&f) {
                    t.add(&bytes);
                }
            }
        }
        t.print("user");
    }

    /// Decodes every clip and block that the inventory finds; prints per-class success counts.
    #[test]
    #[ignore = "needs the TMUF GameData folder"]
    fn decode_game_data() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let mut files = Vec::new();
        walk(&tmf_paths::game_dir_of(&packs).join("GameData"), &mut files);
        let mut per_class: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
        let (mut clips_ok, mut clips_bad, mut files_ok, mut files_bad, mut with_media) = (0, 0, 0, 0, 0);
        let (mut groups, mut triggers, mut first_error, mut tree_clips, mut tree_blocks) = (0, 0, None, 0, 0);
        let mut old = 0;
        let mut unread = std::collections::BTreeSet::new();
        for f in &files {
            let file = f.file_name().unwrap_or_default().to_string_lossy();
            let Ok(bytes) = std::fs::read(f) else { continue };
            match media_clips(&bytes) {
                Ok(m) => {
                    files_ok += 1;
                    with_media += usize::from(m.intro.is_some() || m.in_game.is_some() || m.end_race.is_some() || m.root.is_some());
                    let singles = [&m.intro, &m.podium, &m.root, &m.replay].into_iter().flatten();
                    let grouped = [&m.in_game, &m.end_race].into_iter().flatten().flat_map(|g| &g.clips);
                    for c in singles.chain(grouped) {
                        tree_clips += 1;
                        tree_blocks += c.tracks.iter().map(|t| t.blocks.len()).sum::<usize>();
                    }
                    for g in [&m.in_game, &m.end_race].into_iter().flatten() {
                        groups += 1;
                        triggers += g.triggers.len();
                        assert_eq!(g.clips.len(), g.triggers.len());
                    }
                }
                Err(e) => {
                    files_bad += 1;
                    first_error.get_or_insert(e.to_string());
                }
            }
            let Ok(gbx) = Gbx::parse(&bytes) else { continue };
            if let (Ok(m), Ok(inv)) = (media_clips(&bytes), media_inventory(&bytes)) {
                let n = [&m.intro, &m.podium, &m.root, &m.replay].into_iter().flatten().count()
                    + [&m.in_game, &m.end_race].into_iter().flatten().map(|g| g.clips.len()).sum::<usize>();
                if n != inv.clips.len() {
                    unread.insert(file.to_string());
                }
            }
            let mut bodies = vec![(gbx.body.clone(), gbx.header.num_nodes, normalize(gbx.header.class_id))];
            for at in embedded_gbx_offsets(&gbx.body) {
                if let Ok(inner) = Gbx::parse(&gbx.body[at..]) {
                    bodies.push((inner.body.clone(), inner.header.num_nodes, normalize(inner.header.class_id)));
                }
            }
            old += usize::from(bodies.iter().any(|(b, ..)| b.windows(4).any(|w| w == 0x2407_7002u32.to_le_bytes())));
            for (body, nodes, root) in bodies {
                let inv = scan_body(&body, nodes, root);
                for c in &inv.clips {
                    if c.offset == 0 && root == CLIP {
                        continue;
                    }
                    match decode_clip_at(&body, c.offset) {
                        Ok(_) => clips_ok += 1,
                        Err(e) => {
                            clips_bad += 1;
                            unread.insert(file.to_string());
                            first_error.get_or_insert(e.to_string());
                        }
                    }
                }
                for b in inv.blocks() {
                    let e = per_class.entry(b.class_id).or_default();
                    match decode_block_at(&body, b.offset) {
                        Ok(_) => e.0 += 1,
                        Err(err) => {
                            e.1 += 1;
                            unread.insert(file.to_string());
                            first_error.get_or_insert(err.to_string());
                        }
                    }
                }
            }
        }
        println!("tracks and replays with clips in old chunks: {old}");
        assert!(old >= 34, "{old}");
        println!("files: {files_ok} decoded, {files_bad} failed, {with_media} with media; groups {groups}, triggers {triggers}, clips {tree_clips}, blocks {tree_blocks}");
        println!("clips (standalone): {clips_ok} ok, {clips_bad} failed");
        for (class, (ok, bad)) in &per_class {
            println!("  {class:08X} {:<38} ok {ok:>6} failed {bad}", class_name(*class).unwrap_or("UNKNOWN"));
        }
        if let Some(e) = first_error {
            println!("first error: {e}");
        }
        // Its own clip lies in the chunk of its game version (`tmf_replay::clip::read_old_clip`).
        assert_eq!((files_bad, unread.iter().map(String::as_str).collect::<Vec<_>>()), (0, vec!["Bench.Replay.Gbx"]));
    }
}
