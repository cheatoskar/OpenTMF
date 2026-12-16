//! What a frame hands to the renderer: camera-facing billboards and flat ribbon triangles.

use bytemuck::{Pod, Zeroable};

/// One quad, laid out exactly like `tmf_render::Particle` (`bytemuck::cast_slice` converts a
/// slice; tmf-fx does not depend on the renderer).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Billboard {
    /// Centre in world space (metres, Y up).
    pub position: [f32; 3],
    /// Rotation around the view axis in radians.
    pub rotation: f32,
    /// Full width and height in metres.
    pub size: [f32; 2],
    /// RGBA multiplier; alpha scales the coverage.
    pub color: [f32; 4],
    /// `[u0, v0, u1, v1]`.
    pub uv_rect: [f32; 4],
    /// Zero: faces the camera; otherwise the quad's height runs along this direction.
    pub axis: [f32; 3],
}

/// Vertex of a ribbon (wheel marks, light trails): a triangle list in world space. Same layout
/// as `tmf_render::RibbonVertex`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RibbonVertex {
    pub position: [f32; 3],
    /// u across the ribbon (0…1), v along it (metres × the type's scale, repeats).
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blend {
    /// `src · a + dst · (1 − a)`.
    Alpha,
    /// `src · a + dst`.
    Additive,
}

/// Texture of a batch: the model's material (or shader) and the bitmap it resolves to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FxTexture {
    /// Plain pack path of the material or shader.
    pub material: Option<String>,
    /// Plain pack path of the `CPlugBitmap` (`*.Texture.Gbx`) if resolved.
    pub texture: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BillboardBatch {
    pub texture: FxTexture,
    pub blend: Blend,
    /// Back to front for [`Blend::Alpha`].
    pub billboards: Vec<Billboard>,
}

#[derive(Clone, Debug)]
pub struct RibbonBatch {
    pub texture: FxTexture,
    pub blend: Blend,
    /// Triangle list (6 vertices per segment), counter-clockwise seen from above.
    pub vertices: Vec<RibbonVertex>,
}

/// Everything to draw for one frame. Draw ribbons first (they lie on the ground), then the
/// billboard batches in the given order (farthest batch first).
#[derive(Clone, Debug, Default)]
pub struct FxFrame {
    pub ribbons: Vec<RibbonBatch>,
    pub billboards: Vec<BillboardBatch>,
}

impl FxFrame {
    pub fn billboard_count(&self) -> usize {
        self.billboards.iter().map(|b| b.billboards.len()).sum()
    }
    pub fn ribbon_segment_count(&self) -> usize {
        self.ribbons.iter().map(|b| b.vertices.len() / 6).sum()
    }
}

/// Camera for sorting and for the quad pivot (`RefPos`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxCamera {
    pub position: [f32; 3],
    /// Unit vectors in world space.
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
}

impl FxCamera {
    /// Camera at `position` looking along `forward` with world up +Y.
    pub fn looking(position: [f32; 3], forward: [f32; 3]) -> Self {
        use crate::math::{cross, normalize};
        let f = normalize(forward);
        let mut r = normalize(cross([0.0, 1.0, 0.0], f));
        if r == [0.0; 3] {
            r = [1.0, 0.0, 0.0];
        }
        let u = cross(f, r);
        Self {
            position,
            right: r,
            up: u,
            forward: f,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn billboard_layout_matches_renderer_particle() {
        // tmf_render::Particle: position, rotation, size, color, uv_rect, axis = 17 floats.
        assert_eq!(std::mem::size_of::<Billboard>(), 17 * 4);
        assert_eq!(std::mem::offset_of!(Billboard, size), 16);
        assert_eq!(std::mem::offset_of!(Billboard, color), 24);
        assert_eq!(std::mem::offset_of!(Billboard, uv_rect), 40);
        assert_eq!(std::mem::offset_of!(Billboard, axis), 56);
    }

    #[test]
    fn ribbon_vertex_layout_matches_renderer() {
        // tmf_render::RibbonVertex: position, uv, color = 9 floats.
        assert_eq!(std::mem::size_of::<RibbonVertex>(), 9 * 4);
        assert_eq!(std::mem::offset_of!(RibbonVertex, uv), 12);
        assert_eq!(std::mem::offset_of!(RibbonVertex, color), 20);
    }
}
