//! Vertex-lighting parameters of an environment collection (`CGameCtnCollection`,
//! `Collections\<Env>.TMCollection.Gbx` or `.TMElementColl.Gbx` in the environment's pack).
//!
//! Chunk 0x03033024 (version 3): u32, f32 0, f32 1, u32 `VertexLighting`,
//! f32 `ColorVertexMin`, f32 `ColorVertexMax`. The original copies min and max - min into
//! two globals when the collection loads and uploads them as the shader
//! constant `GbxPrelight_ScaleTrans` = (max - min, min, 0, 1) (shader constant id 170; the CPU
//! twin scales the prelight with `vc * (max - min) + min`). The generic node reader stops before this chunk
//! (unknown chunk 0x03033009), so the body is searched for it.

use tmf_pak::PackSet;

use crate::gbx::{FACADE, Gbx};
use crate::{Error, Result};

const CLASS_COLLECTION: u32 = 0x0303_3000;
const CHUNK_VERTEX_LIGHTING: u32 = 0x0303_3024;

/// `VertexLighting` and `ColorVertexMin/Max` of a collection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexLighting {
    /// 0 none, 1 "Sunrise" (all environments but Stadium), 2 "Nations" (Stadium).
    pub mode: u32,
    pub color_min: f32,
    pub color_max: f32,
}

impl VertexLighting {
    /// `GbxPrelight_ScaleTrans.xy`: `ModCV = saturate(x * vertex colour + y)`. In mode 2 the original
    /// writes the literal `1` for `ModCV` into the vertex shader instead.
    pub fn prelight_scale_trans(&self) -> [f32; 2] {
        if self.mode == 2 {
            [0.0, 1.0]
        } else {
            let min = self.color_min.clamp(0.0, 1.0);
            [self.color_max.clamp(0.0, 1.0) - min, min]
        }
    }
}

/// Parses chunk 0x03033024 out of a collection body.
pub fn parse_vertex_lighting(body: &[u8]) -> Option<VertexLighting> {
    let id = CHUNK_VERTEX_LIGHTING.to_le_bytes();
    let u32_at = |p: usize| Some(u32::from_le_bytes(body.get(p..p + 4)?.try_into().ok()?));
    let f32_at = |p: usize| u32_at(p).map(f32::from_bits);
    (0..(body.len() + 1).saturating_sub(36)).rev().find_map(|p| {
        if body[p..p + 4] != id || u32_at(p + 4)? != 3 || u32_at(p + 32)? != FACADE {
            return None;
        }
        Some(VertexLighting { mode: u32_at(p + 20)?, color_min: f32_at(p + 24)?, color_max: f32_at(p + 28)? })
    })
}

/// The collection of `environment` (pack name, e.g. `Rally`).
pub fn vertex_lighting(packs: &PackSet, environment: &str) -> Result<VertexLighting> {
    let entry = packs
        .find_by_class(CLASS_COLLECTION)
        .into_iter()
        .find(|e| e.pack.eq_ignore_ascii_case(environment) && e.path.to_ascii_lowercase().starts_with("collections\\"))
        .ok_or_else(|| Error::NotFound(format!("collection of {environment}")))?;
    let gbx = Gbx::parse(&packs.read_ref(entry.file_ref)?)?;
    parse_vertex_lighting(&gbx.body)
        .ok_or_else(|| Error::Format(format!("{}: chunk 03033024 missing", entry.path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rally_chunk() {
        let mut body = vec![0u8; 8];
        for w in [CHUNK_VERTEX_LIGHTING, 3, 1, 0, 1.0f32.to_bits(), 1, 0.65f32.to_bits(), 1.0f32.to_bits(), FACADE] {
            body.extend_from_slice(&w.to_le_bytes());
        }
        let v = parse_vertex_lighting(&body).unwrap();
        assert_eq!(v, VertexLighting { mode: 1, color_min: 0.65, color_max: 1.0 });
        let [s, t] = v.prelight_scale_trans();
        assert!((s - 0.35).abs() < 1e-6 && (t - 0.65).abs() < 1e-6);
        assert_eq!(VertexLighting { mode: 2, color_min: 0.0, color_max: 1.0 }.prelight_scale_trans(), [0.0, 1.0]);
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn all_environments() {
        let packs = PackSet::open(r"C:\Program Files (x86)\TmUnitedForever\Packs").unwrap();
        let want = [
            ("Stadium", 2, 0.0),
            ("Island", 1, 0.0),
            ("Bay", 1, 0.0),
            ("Coast", 1, 0.0),
            ("Rally", 1, 0.65),
            ("Speed", 1, 0.5),
            ("Alpine", 1, 0.6),
        ];
        for (env, mode, min) in want {
            let v = vertex_lighting(&packs, env).unwrap();
            assert_eq!((v.mode, v.color_max), (mode, 1.0), "{env}");
            assert!((v.color_min - min).abs() < 1e-6, "{env}: {v:?}");
        }
    }
}
