//! CPU animation of `Tween` meshes (the stadium flags): a mesh carries every frame of a
//! sub-visual sequence one after the other, the index buffer addresses the first one. The
//! original blends two frames in the vertex shader (`Tween TDiff_Spec`: position and normal
//! `P0*(1-w) + P1*w`); here each animated instance owns a copy of one frame in the vertex buffer
//! that is rewritten when the frame pair changes.

use std::sync::Arc;

use glam::Vec3;

use crate::scene::{GpuVertex, snorm8};
use crate::texture::TweenTrack;

/// Frames of one mesh. A mesh counts as a tween mesh when its vertices are a whole multiple (at
/// least 8) of the highest index addressed.
pub struct TweenFrames {
    pub len: usize,
    pub count: usize,
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
}

impl TweenFrames {
    pub fn from_mesh(m: &tmf_scene::Mesh) -> Option<Self> {
        let len = m.indices.iter().copied().max()? as usize + 1;
        let count = m.vertices.len() / len;
        if count < 8 || m.vertices.len() != count * len {
            return None;
        }
        Some(TweenFrames {
            len,
            count,
            pos: m.vertices.iter().map(|v| v.position).collect(),
            nrm: m
                .vertices
                .iter()
                .map(|v| Vec3::from_array(v.normal).normalize_or_zero().to_array())
                .collect(),
        })
    }
}

pub struct TweenLive {
    pub track: TweenTrack,
    pub frames: Arc<TweenFrames>,
    /// First vertex of the instance's copy in the vertex buffer.
    pub base_vertex: u32,
    pub verts: Vec<GpuVertex>,
    last: Option<(u32, u32, u32)>,
}

impl TweenLive {
    pub fn new(track: TweenTrack, frames: Arc<TweenFrames>, base_vertex: u32, verts: Vec<GpuVertex>) -> Self {
        TweenLive { track, frames, base_vertex, verts, last: None }
    }

    /// Rewrites the vertices for `time_s`; false when the visible pair and weight (1/64 steps)
    /// did not change.
    pub fn update(&mut self, time_s: f64) -> bool {
        let Some((a, b, w)) = self.track.sample(time_s) else {
            return false;
        };
        let key = (a, b, (w * 64.0).round() as u32);
        if self.last == Some(key) {
            return false;
        }
        self.last = Some(key);
        let n = self.frames.count as u32;
        let (a, b) = (a.min(n - 1) as usize * self.frames.len, b.min(n - 1) as usize * self.frames.len);
        let w = key.2 as f32 / 64.0;
        for (i, v) in self.verts.iter_mut().enumerate() {
            let p = Vec3::from_array(self.frames.pos[a + i]).lerp(Vec3::from_array(self.frames.pos[b + i]), w);
            let nm = Vec3::from_array(self.frames.nrm[a + i])
                .lerp(Vec3::from_array(self.frames.nrm[b + i]), w)
                .normalize_or_zero();
            v.pos = p.to_array();
            v.normal = [snorm8(nm.x), snorm8(nm.y), snorm8(nm.z), 0];
        }
        true
    }
}
