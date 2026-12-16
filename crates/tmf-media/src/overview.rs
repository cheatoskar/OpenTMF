//! Flat descriptions of a clip for lists, timelines and the command-line dump.

use tmf_gbx::mediatracker::{Block, Clip, SoundChunk};

#[derive(Clone, Debug, PartialEq)]
pub struct BlockInfo {
    pub kind: &'static str,
    pub start: f32,
    pub end: f32,
    pub keys: usize,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    pub name: String,
    pub keep_playing: bool,
    pub blocks: Vec<BlockInfo>,
}

/// Number of keys (or 1 for blocks that only have a start and an end).
pub fn key_count(b: &Block) -> usize {
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => keys.len(),
        Block::Fade { keys, .. } => keys.len(),
        Block::Text { effect, .. } | Block::Image { effect, .. } => effect.keys.len(),
        Block::Triangles2D(t) | Block::Triangles3D(t) => t.times.len(),
        Block::Shake { keys } => keys.len(),
        Block::MusicEffect { keys } => keys.len(),
        Block::FxColors { keys } => keys.len(),
        Block::Time { keys } => keys.len(),
        Block::CameraOrbital { keys } => keys.len(),
        Block::FxBloom { keys } => keys.len(),
        Block::FxBlurDepth { keys } => keys.len(),
        Block::Stereo3d { keys } => keys.len(),
        Block::Sound(s) => s.keys().len(),
        Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. } => 1,
    }
}

/// Times of the block's keys in seconds (start and end for blocks without keys).
pub fn key_times(b: &Block) -> Vec<f32> {
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => keys.iter().map(|k| k.time).collect(),
        Block::Fade { keys, .. } => keys.iter().map(|k| k.time).collect(),
        Block::Text { effect, .. } | Block::Image { effect, .. } => effect.keys.iter().map(|k| k.time).collect(),
        Block::Triangles2D(t) | Block::Triangles3D(t) => t.times.clone(),
        Block::Shake { keys } => keys.iter().map(|k| k.time).collect(),
        Block::MusicEffect { keys } => keys.iter().map(|k| k.time).collect(),
        Block::FxColors { keys } => keys.iter().map(|k| k.time).collect(),
        Block::Time { keys } => keys.iter().map(|k| k.time).collect(),
        Block::CameraOrbital { keys } => keys.iter().map(|k| k.time).collect(),
        Block::FxBloom { keys } => keys.iter().map(|k| k.time).collect(),
        Block::FxBlurDepth { keys } => keys.iter().map(|k| k.time).collect(),
        Block::Stereo3d { keys } => keys.iter().map(|k| k.time).collect(),
        Block::Sound(s) => s.keys().iter().map(|k| k.time).collect(),
        Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. } => {
            let (a, b) = b.range();
            vec![a, b]
        }
    }
}

/// One line of content: text, camera name, file path, ghost node.
pub fn detail(b: &Block) -> String {
    match b {
        Block::Text { text, .. } => text.clone(),
        Block::Image { image, .. } => image.path.clone(),
        Block::CameraGame { camera, .. } => camera.clone(),
        Block::Sound(s) => {
            let looping = if s.looping() { ", loop" } else { "" };
            format!("{}{looping}", s.path())
        }
        Block::Ghost { ghost_node, offset, .. } => format!("ghost node {ghost_node}, offset {offset:.2} s"),
        Block::Fade { color, .. } => format!("color {:.2} {:.2} {:.2}", color[0], color[1], color[2]),
        Block::Triangles2D(t) | Block::Triangles3D(t) => format!("{} triangles", t.triangles.len()),
        _ => String::new(),
    }
}

pub fn block_info(b: &Block) -> BlockInfo {
    let (start, end) = b.range();
    BlockInfo { kind: b.kind(), start, end, keys: key_count(b), detail: detail(b) }
}

pub fn tracks(clip: &Clip) -> Vec<TrackInfo> {
    clip.tracks
        .iter()
        .map(|t| TrackInfo { name: t.name.clone(), keep_playing: t.keep_playing, blocks: t.blocks.iter().map(block_info).collect() })
        .collect()
}

/// Whether a sound block stores its settings in a layout this crate decodes (always true for decoded ones).
pub fn sound_has_settings(b: &Block) -> bool {
    matches!(b, Block::Sound(s) if s.chunks.iter().any(|c| matches!(c, SoundChunk::Play { .. } | SoundChunk::Play2 { .. })))
}
